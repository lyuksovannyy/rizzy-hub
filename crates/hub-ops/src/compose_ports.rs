//! Writes the ports of a Compose file out in full: `8080` alone means the pair `8080:8080`.

use serde_norway::Value;

use crate::compose::{pair_of, scalar};
use crate::compose_edit::{Lines, accept};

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
        if let Some(entries) = ports.value.strip_prefix('[').and_then(|value| value.strip_suffix(']')) {
            if !entries.replace("${", "").contains(['[', '{']) {
                let filled: Vec<String> = entries.split(',').map(filled_entry).collect();
                file.rewrite(at..at + 1, ports.token, &format!("[{}]", filled.join(",")));
            }
            continue;
        }
        for item in file.items(&file.place(at)) {
            if let Some(pair) = item.value.as_deref().and_then(pair_of) {
                file.rewrite(item.at..item.end, item.token, &format!("\"{pair}\""));
            }
        }
    }

    let after = file.text();
    if after == text {
        return after;
    }

    accept(before, after, fill).unwrap_or_else(|_| text.to_owned())
}

/// One entry of a list on one line, with the spaces around it.
fn filled_entry(entry: &str) -> String {
    let port = entry.trim();
    let bare = ["\"", "'"]
        .into_iter()
        .find_map(|quote| port.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(port);

    match pair_of(bare) {
        Some(pair) => entry.replacen(port, &format!("\"{pair}\""), 1),
        None => entry.to_owned(),
    }
}

fn fill(root: &mut Value) {
    let services = root.get_mut("services").and_then(Value::as_mapping_mut);
    for (_, service) in services.into_iter().flatten() {
        let ports = service.get_mut("ports").and_then(Value::as_sequence_mut);
        for port in ports.into_iter().flatten() {
            if let Some(pair) = scalar(port).as_deref().and_then(pair_of) {
                *port = pair.into();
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
        for text in [
            "",
            "services: [",
            "services: {web: {image: x, ports: [80]}}\n",
            "services:\n  a:\n    image: x\n    ports:\n      - &p 80\n  b:\n    image: x\n    ports:\n      - 81\n      - *p\n",
        ] {
            assert_eq!(fill_ports(text), text);
        }
    }
}
