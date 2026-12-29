//! The ports of a Compose file as they are written: where each one stands, and in full, for `8080`
//! alone means the pair `8080:8080`.

use std::collections::BTreeMap;
use std::ops::Range;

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
    /// Its whole list comes through an alias or a merge, it carries an anchor that would go with
    /// it, or it isn't a port at all. An entry that is an alias itself can be written anew.
    Unknown,
}

/// Where the entries of each service's `ports:` stand, in their order. Empty for a file that isn't
/// YAML or has no `services:` on a line of its own.
pub fn places(text: &str) -> BTreeMap<String, Vec<PortPlace>> {
    let Ok(mut root) = serde_norway::from_str::<Value>(text) else {
        return BTreeMap::new();
    };
    let unmerged = root.clone();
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
        .filter_map(|(key, body)| Some((key, scalar(key)?, body.get("ports")?.as_sequence()?)))
        .map(|(key, name, ports)| {
            let service = file.place(file.child(&services, &name).map_or(services.at, |(at, _)| at));
            let list = file.child(&service, "ports");
            let start = list.as_ref().map_or(service.at, |(at, _)| *at);
            let own = list.filter(|(_, key)| !key.value.starts_with('*'));
            let items = own
                .as_ref()
                .map_or_else(Vec::new, |(at, _)| file.items(&file.place(*at)));

            let is_merged = unmerged
                .get("services")
                .and_then(|services| services.get(key)?.get("ports"))
                .is_none();
            let written_there = lines_of(&file, start..file.place(start).end);
            let marks = marks(&written_there);
            let is_shared = is_merged
                || marks.iter().any(|(mark, before)| {
                    *mark == '*'
                        && ["ports", &name, "services"]
                            .iter()
                            .any(|key| ends_with_key(before, key))
                });
            // In a `[…]` it can't be told which entry it is, so it counts for all of them.
            let is_anchored = marks
                .iter()
                .any(|(mark, before)| *mark == '&' && before.ends_with(['[', ',']));

            let places = ports
                .iter()
                .enumerate()
                .map(|(index, port)| {
                    let item = items.get(index).filter(|_| items.len() == ports.len());
                    let at = match (item, &own) {
                        (Some(item), _) => item.at,
                        (None, Some((at, _))) => *at,
                        (None, None) => service.at,
                    };
                    let is_named = item.map_or(is_anchored, |item| {
                        let entry = lines_of(&file, item.at..item.end);
                        self::marks(&entry[item.token.start..])
                            .iter()
                            .any(|(mark, _)| *mark == '&')
                    });

                    PortPlace {
                        line: at + 1,
                        block_line: at - service.at + 1,
                        written: if is_shared || is_named {
                            Written::Unknown
                        } else {
                            written(port)
                        },
                    }
                })
                .collect();

            (name, places)
        })
        .collect()
}

fn lines_of(file: &Lines, range: Range<usize>) -> String {
    range.map(|at| file.line(at).to_owned() + "\n").collect()
}

/// Every `*` and `&` that begins a value in `text`, so none in quotes, in a comment or inside a
/// word, each with what stands before it.
fn marks(text: &str) -> Vec<(char, &str)> {
    let mut found = Vec::new();
    // After the last character that is neither a space nor in a comment.
    let (mut at, mut said) = (0, 0);
    while let Some(c) = text[at..].chars().next() {
        let before = &text[..said];
        let after_space = said < at || at == 0;
        let begins = before.is_empty() || before.ends_with(['[', '{', ',']) || before.ends_with(':') && after_space;
        let length = match c {
            '#' if after_space => {
                at += text[at..].find('\n').unwrap_or(text.len() - at);
                continue;
            }
            '"' | '\'' if begins => quoted_end(&text[at..]).unwrap_or(1),
            _ => c.len_utf8(),
        };
        if matches!(c, '*' | '&') && begins {
            found.push((c, before));
        }
        at += length;
        if !c.is_whitespace() {
            said = at;
        }
    }

    found
}

/// Whether `before` ends with `key:`, with or without quotes.
fn ends_with_key(before: &str, key: &str) -> bool {
    before
        .strip_suffix(':')
        .is_some_and(|before| before.trim_end().trim_end_matches(['"', '\'']).ends_with(key))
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
        // These stand there themselves. The one that others copy can't be written anew alone.
        assert_eq!(places["own"], [on(18, 4, Written::Plain), on(19, 5, Written::Unknown)]);
        assert_eq!(places["last"], [on(23, 4, Written::Plain)]);
    }

    #[test]
    fn only_an_alias_or_an_anchor_of_the_ports_hides_how_they_are_written() {
        let base = "x-ports: &p [80]\nx-port: &one 80\nx-base: &base {image: x, ports: [80]}\nservices:\n";
        for (service, expected) in [
            ("web: {image: x, command: \"*\", ports: [80]}", Written::Plain),
            ("web: {image: x, command: 0 * * * *, ports: [80]}", Written::Plain),
            (
                "web: {image: x, command: it's a:*, ports: [80]} # ports: *p",
                Written::Plain,
            ),
            (
                "web: {labels: {rule: 'Host(`*.lan`), *'}, ports: ['${PORT}:80']}",
                Written::PortFromVariable,
            ),
            ("web: {<<: *base, ports: [80]}", Written::Plain),
            ("web: &web {image: &image x, ports: [*one]}", Written::Plain),
            ("web: {image: x, ports: *p}", Written::Unknown),
            ("web: {image: x, \"ports\": *p}", Written::Unknown),
            ("web: {<<: *base}", Written::Unknown),
            ("web: *base", Written::Unknown),
            ("web:\n    image: x\n    ports:\n      *p", Written::Unknown),
            ("web: {image: x, ports: [&own 80]}", Written::Unknown),
            ("web:\n    image: x\n    ports: &own [80]", Written::Plain),
            (
                "web:\n    image: x\n    ports: [ # the page\n      &own 80]",
                Written::Unknown,
            ),
            (
                "web:\n    ports:\n      - target: 80\n        published: &own 8080",
                Written::Unknown,
            ),
            ("web:\n    ports:\n      - 8080:80 # & *p", Written::Plain),
        ] {
            let places = places(&format!("{base}  {service}\n"));
            assert_eq!(places["web"].len(), 1, "{service}");
            assert_eq!(places["web"][0].written, expected, "{service}");
        }
        assert_eq!(
            places("x: &base {ports: [80]}\nservices: {web: *base}\n")["web"][0].written,
            Written::Unknown
        );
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
