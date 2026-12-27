//! Writes the ports of a Compose file out in full: `8080` alone means the pair `8080:8080`.

use serde_norway::Value;

use crate::compose::{pair_of, scalar};
use crate::compose_edit::{Lines, accept, quoted_end};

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
    use super::fill_ports;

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
