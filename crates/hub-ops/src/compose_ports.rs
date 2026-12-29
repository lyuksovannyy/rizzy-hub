//! The ports of a Compose file as they are written: where each one stands, and in full, for `8080`
//! alone means the pair `8080:8080`.

use std::collections::BTreeMap;

use serde_norway::Value;

use crate::compose::{pair_of, scalar};
use crate::compose_edit::{Lines, accept, quoted_end};

/// Where an entry under `ports:` stands, in lines counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortPlace {
    pub line: usize,
    /// In what `compose_edit::block` answers for its service.
    pub block_line: usize,
    pub written: Written,
}

/// Which part of an entry comes from a variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    Plain,
    /// The port on the machine does, by itself or with other parts.
    PortFromVariable,
    OtherFromVariable,
    /// It comes through an alias or a merge, or it isn't a port at all.
    Unknown,
}

/// Where the entries of each service's `ports:` stand, in their order. Empty for a file that isn't
/// YAML or has no `services:` on a line of its own.
pub fn places(text: &str) -> BTreeMap<String, Vec<PortPlace>> {
    let Ok(mut root) = serde_norway::from_str::<Value>(text) else {
        return BTreeMap::new();
    };
    // One that can't be merged leaves the ports a service has by itself.
    let _ = root.apply_merge();
    let file = Lines::of(text);
    let Some(services) = file.top_level("services") else {
        return BTreeMap::new();
    };

    root.get("services")
        .and_then(Value::as_mapping)
        .into_iter()
        .flatten()
        .filter_map(|(name, body)| Some((scalar(name)?, body.get("ports")?.as_sequence()?)))
        .map(|(name, ports)| {
            let service = file.place(file.child(&services, &name).map_or(services.at, |(at, _)| at));
            let own = file
                .child(&service, "ports")
                .filter(|(_, key)| !key.value.starts_with('*'));
            let lines: Vec<usize> = match &own {
                Some((at, _)) => {
                    let items = file.items(&file.place(*at));
                    match items.len() == ports.len() {
                        true => items.iter().map(|item| item.at).collect(),
                        false => vec![*at; ports.len()],
                    }
                }
                None => vec![service.at; ports.len()],
            };
            let is_shared = own.is_none() && (service.at..service.end).any(|at| file.line(at).contains('*'));
            let places = ports
                .iter()
                .zip(lines)
                .map(|(port, at)| PortPlace {
                    line: at + 1,
                    block_line: at - service.at + 1,
                    written: if is_shared { Written::Unknown } else { written(port) },
                })
                .collect();

            (name, places)
        })
        .collect()
}

fn written(port: &Value) -> Written {
    let (host, all) = match port {
        Value::Mapping(map) => {
            let field = |key: &str| map.get(key).and_then(scalar).unwrap_or_default();
            let all = ["host_ip", "published", "target", "protocol"].map(field).concat();
            (field("published"), all)
        }
        other => {
            let Some(spec) = scalar(other) else {
                return Written::Unknown;
            };
            let host = match split_outside(&spec, ':')[..] {
                [.., host, _] => host,
                // Alone it is the port on both sides, with the protocol behind it.
                _ => split_outside(&spec, '/')[0],
            };
            (host.to_owned(), spec)
        }
    };

    match (host.contains('$'), all.contains('$')) {
        (true, _) => Written::PortFromVariable,
        (false, true) => Written::OtherFromVariable,
        (false, false) => Written::Plain,
    }
}

/// Splits at `mark`, but not inside `${PORT:-3000}` or `[::]`.
fn split_outside(spec: &str, mark: char) -> Vec<&str> {
    let mut depth = 0_usize;

    spec.split(|c: char| {
        match c {
            '{' | '[' => depth += 1,
            '}' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        c == mark && depth == 0
    })
    .collect()
}

/// The file with every single port under `ports:` written as a pair, as `Stack::parse` reads it
/// anyway. Variables, long forms and anything unusual stay as they are.
pub fn fill_ports(text: &str) -> String {
    let Ok(before) = serde_norway::from_str::<Value>(text) else {
        return text.to_owned();
    };

    let mut file = Lines::of(text);
    for service in file.services() {
        let Some((at, ports)) = file.child(&service, "ports") else {
            continue;
        };
        if ports.value.starts_with('[') {
            fill_brackets(&mut file, at, ports.token.start);
            continue;
        }
        for item in file.items(&file.place(at)) {
            if let Some(pair) = filled(&file.line(item.at)[item.token.clone()]) {
                file.rewrite(item.at..item.end, item.token, &pair);
            }
        }
    }

    let after = file.text();
    if after == text {
        return after;
    }
    let Ok(written) = serde_norway::from_str::<Value>(&after) else {
        return text.to_owned();
    };

    accept(before, after, |root| take_pairs(root, &written)).unwrap_or_else(|_| text.to_owned())
}

/// Fills the entries of the `[…]` that begins at `from`, on as many lines as it takes.
fn fill_brackets(file: &mut Lines, mut at: usize, mut from: usize) {
    let mut depth = 0_usize;
    loop {
        let line = file.line(at).to_owned();
        let mut new = line[..from].to_owned();
        let (mut start, mut end) = (from, from);
        // What stands between two commas of the list itself.
        let entry = |depth: usize, text: &str| match filled(text.trim()) {
            Some(pair) if depth == 1 => text.replacen(text.trim(), &pair, 1),
            _ => text.to_owned(),
        };
        while let Some(c) = line[end..].chars().next() {
            match c {
                '"' | '\'' => match quoted_end(&line[end..]) {
                    Some(length) => {
                        end += length;
                        continue;
                    }
                    None => return,
                },
                '#' if end == 0 || line[..end].ends_with([' ', '\t']) => break,
                ',' | '[' | '{' | ']' | '}' => {
                    new += &entry(depth, &line[start..end]);
                    new.push(c);
                    start = end + 1;
                    match c {
                        '[' | '{' => depth += 1,
                        ']' | '}' => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        end = start;
                        break;
                    }
                }
                _ => {}
            }
            end += c.len_utf8();
        }
        new += &entry(depth, &line[start..end]);
        new += &line[end..];
        file.set_line(at, &new);

        (at, from) = (at + 1, 0);
        if depth == 0 || at == file.count() {
            return;
        }
    }
}

/// The pair for a single port as it is written, with or without quotes.
fn filled(port: &str) -> Option<String> {
    let bare = ['"', '\'']
        .into_iter()
        .find_map(|quote| port.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(port);
    // YAML reads some digits as another number.
    let read = serde_norway::from_str::<Value>(port).ok()?;

    pair_of(bare)
        .filter(|_| scalar(&read).as_deref() == Some(bare))
        .map(|pair| format!("\"{pair}\""))
}

/// Takes over from `written` every port that is there as the pair of the one here.
fn take_pairs(root: &mut Value, written: &Value) {
    let services = root.get_mut("services").and_then(Value::as_mapping_mut);
    for (name, service) in services.into_iter().flatten() {
        let ports = service.get_mut("ports").and_then(Value::as_sequence_mut);
        let new = written
            .get("services")
            .and_then(|services| services.get(name)?.get("ports")?.as_sequence());
        for (port, new) in ports.into_iter().flatten().zip(new.into_iter().flatten()) {
            let pair = scalar(port).as_deref().and_then(pair_of);
            if pair.is_some() && pair.as_deref() == new.as_str() {
                *port = new.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PortPlace, Written, fill_ports, places, written};
    use crate::compose_edit::block;

    /// The lines of a service's ports, in the file and in its block.
    fn lines(text: &str, service: &str) -> Vec<(usize, usize)> {
        places(text)[service]
            .iter()
            .map(|place| (place.line, place.block_line))
            .collect()
    }

    #[test]
    fn every_port_is_found_on_its_line_of_the_file_and_of_its_block() {
        let text = r#"# mine
services:

  web:
    image: x
    ports:
      # the page
      - 8080:80   # 1

      - "8443:443"
      - target: 90
        published: 9090
      - '53:53/udp'
  "api":
    image: x
    ports: ["3000:3000", 3001] # api
  spread:
    ports: [
      3002,
      3003
    ]
    image: x
  old:
    image: x
    ports:
    - 25
  quiet:
    image: x
  one-line: {image: x, ports: [81, "${PORT}:80"]}
"#;
        for text in [text.to_owned(), text.replace('\n', "\r\n")] {
            assert_eq!(lines(&text, "web"), [(8, 5), (10, 7), (11, 8), (13, 10)]);
            assert_eq!(lines(&text, "api"), [(16, 3), (16, 3)]);
            assert_eq!(lines(&text, "spread"), [(18, 2), (18, 2)]);
            assert_eq!(lines(&text, "old"), [(26, 4)]);
            assert_eq!(lines(&text, "one-line"), [(29, 1), (29, 1)]);
            assert_eq!(places(&text)["one-line"][1].written, Written::PortFromVariable);
            assert!(!places(&text).contains_key("quiet"));

            // What a line of the block says is what that line of the file says.
            for service in ["web", "api", "spread", "old"] {
                let block = block(&text, service).unwrap();
                for (line, block_line) in lines(&text, service) {
                    let in_file = text.lines().nth(line - 1).unwrap();
                    assert_eq!(block.lines().nth(block_line - 1).unwrap().trim(), in_file.trim());
                }
            }
        }

        assert_eq!(lines("services: {web: {image: x, ports: [80]}}\n", "web"), [(1, 1)]);
        for text in ["", "services: [", "{\"services\": {\"web\": {\"ports\": [80]}}}"] {
            assert!(places(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn ports_that_come_through_an_anchor_stand_on_the_line_of_their_service() {
        let text = r#"x-ports: &ports
  - 8080:80
  - 8443:443
x-base: &base
  image: x
  ports: ["8081:80"]
services:
  web:
    image: x
    ports: *ports
  api:
    <<: *base
    restart: always
  copy: *base
  own:
    <<: *base
    ports: &own
      - 8082:80
      - &one 8083:80
  last:
    image: x
    ports:
      - *one
"#;
        let on = |line, block_line, written| PortPlace {
            line,
            block_line,
            written,
        };
        let places = places(text);

        assert_eq!(places["web"], [on(8, 1, Written::Unknown); 2]);
        assert_eq!(places["api"], [on(11, 1, Written::Unknown)]);
        assert_eq!(places["copy"], [on(14, 1, Written::Unknown)]);
        // These stand there themselves, whatever they are called.
        assert_eq!(places["own"], [on(18, 4, Written::Plain), on(19, 5, Written::Plain)]);
        assert_eq!(places["last"], [on(23, 4, Written::Plain)]);
    }

    #[test]
    fn an_entry_tells_which_part_of_it_is_a_variable() {
        for (entry, expected) in [
            ("${PORT}:80", Written::PortFromVariable),
            ("$PORT:80", Written::PortFromVariable),
            ("${PORT}", Written::PortFromVariable),
            ("${PORT:-3000}/udp", Written::PortFromVariable),
            ("'[::]:${PORT}:80'", Written::PortFromVariable),
            ("'${BIND_IP:-0.0.0.0}:${PORT:-3000}:3000'", Written::PortFromVariable),
            ("9000-${LAST}:9000-9002", Written::PortFromVariable),
            ("{target: 80, published: '${PORT}'}", Written::PortFromVariable),
            ("\n  target: 80\n  published: $PORT", Written::PortFromVariable),
            ("${BIND_IP}:3000:3000", Written::OtherFromVariable),
            ("${BIND_IP:-0.0.0.0}:3000:3000", Written::OtherFromVariable),
            ("8080:${INNER:-80}", Written::OtherFromVariable),
            ("8080/${PROTOCOL}", Written::OtherFromVariable),
            ("\n  target: ${INNER}\n  published: 8080", Written::OtherFromVariable),
            ("'[::]:8080:80'", Written::Plain),
            ("8080:80", Written::Plain),
            ("8080", Written::Plain),
            ("\n  target: 80\n  published: 8080", Written::Plain),
            ("[80]", Written::Unknown),
            ("null", Written::Unknown),
        ] {
            assert_eq!(written(&serde_norway::from_str(entry).unwrap()), expected, "{entry}");
        }
    }

    #[test]
    fn single_ports_become_pairs_and_nothing_else_changes() {
        let text = r#"# mine
services:
  web:
    image: x   # tag later
    ports:
      - 8080        # the page
      - "53/udp"
      - '9000-9002'
      - "8443:443"
      - "${PORT}"
      - target: 90
    expose: ["70"]
  api:
    image: x
    ports: [3000, "3001/tcp",'${ADMIN}', 3002:80] # api
  old:
    image: x
    ports:
    - 25
"#;
        let filled = text
            .replace("- 8080  ", "- \"8080:8080\"  ")
            .replace("\"53/udp\"", "\"53:53/udp\"")
            .replace("'9000-9002'", "\"9000-9002:9000-9002\"")
            .replace("[3000, \"3001/tcp\"", "[\"3000:3000\", \"3001:3001/tcp\"")
            .replace("- 25", "- \"25:25\"");

        assert_ne!(text, filled);
        assert_eq!(fill_ports(text), filled);
        assert_eq!(fill_ports(&filled), filled);
        assert_eq!(fill_ports(&text.replace('\n', "\r\n")), filled.replace('\n', "\r\n"));
    }

    #[test]
    fn a_file_it_does_not_understand_stays() {
        for text in ["", "services: [", "services: {web: {image: x, ports: [80]}}\n"] {
            assert_eq!(fill_ports(text), text);
        }
    }

    #[test]
    fn an_entry_it_can_not_write_out_keeps_no_other_from_it() {
        let text = r#"services:
  web:
    image: x
    ports:
      - 8080
      - 0x50
      - !!str 81
      - &p 82
      - *p
  one-line: {image: x, ports: [80]}
  api:
    image: x
    ports: [9000, {target: 9, published: 10}, "9001", 0x51]
  spread:
    image: x
    ports: [ # the page
      8080, '81', # 82, 83
      {target: 84,
       published: 85}, 86
    ]
  last:
    image: x
    ports:
      - "53/udp"
"#;
        let filled = text
            .replace("- 8080\n", "- \"8080:8080\"\n")
            .replace("[9000,", "[\"9000:9000\",")
            .replace("\"9001\"", "\"9001:9001\"")
            .replace("8080, '81',", "\"8080:8080\", \"81:81\",")
            .replace(" 86\n", " \"86:86\"\n")
            .replace("\"53/udp\"", "\"53:53/udp\"");

        assert_eq!(fill_ports(text), filled);
        assert_eq!(fill_ports(&filled), filled);
        assert_eq!(fill_ports(&text.replace('\n', "\r\n")), filled.replace('\n', "\r\n"));
    }
}
