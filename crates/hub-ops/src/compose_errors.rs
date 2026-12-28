//! What is wrong with a Compose file, said to whoever has it open: the line first, then what to do.

use crate::OpsError;

/// `error` is what `Stack::parse` made of `text`.
pub fn explain(error: &OpsError, text: &str) -> String {
    let OpsError::Invalid { what, value } = error else {
        return error.to_string();
    };
    let (line, said) = match *what {
        "compose file" => {
            let (line, message) = located(value);
            (line, in_words(message))
        }
        "service" => match value.split_once(' ') {
            Some((service, "is not a mapping")) => (
                service_line(text, service),
                format!("{service} has no settings under it. Indent them."),
            ),
            Some((service, "has no image")) => (
                service_line(text, service),
                format!("{service} has no image. Name one under `image:`."),
            ),
            _ => (None, sentence(value)),
        },
        "volume" if value.contains(": relative bind mount `") => {
            let (service, rest) = value.split_once(": ").unwrap_or_default();
            let path = rest.split('`').nth(1).unwrap_or_default();
            (
                line_of(text, value),
                format!(
                    "{service} mounts `{path}` from beside the file, and the hub puts no such files on the machine. \
                     Use a named volume or an absolute path."
                ),
            )
        }
        // These name their service first, and put what they mean in backticks.
        what => (
            line_of(text, value),
            sentence(&match value.contains(": ") {
                true => value.clone(),
                false => format!("invalid {what}: {value}"),
            }),
        ),
    };

    match line {
        Some(line) => format!("Line {line}: {said}"),
        None => said,
    }
}

/// The line the YAML parser names, and its message without the place.
fn located(message: &str) -> (Option<usize>, &str) {
    let Some((said, place)) = message.split_once(" at line ") else {
        return (None, message);
    };
    let digits: String = place.chars().take_while(char::is_ascii_digit).collect();

    (digits.parse().ok(), said)
}

fn in_words(message: &str) -> String {
    let message = message.trim_end_matches(',').trim();
    let known = [
        (
            "did not find expected ',' or ']'",
            "A list in [ ] is not closed, or a comma is missing.",
        ),
        (
            "did not find expected ',' or '}'",
            "A list in { } is not closed, or a comma is missing.",
        ),
        (
            "did not find expected key",
            "This line doesn't fit the ones before it. Check its indent.",
        ),
        (
            "did not find expected '-' indicator",
            "This line doesn't fit the list before it. Check its indent.",
        ),
        (
            "mapping values are not allowed",
            "There can't be a second `:` here. Check the indent, or put the value in quotes.",
        ),
        (
            "cannot start any token",
            "Indent with spaces, not tabs, and put odd values in quotes.",
        ),
        (
            "expected a mapping",
            "A Compose file starts with `services:` and lists the services under it.",
        ),
        ("it has no services", "It has no services. List them under `services:`."),
    ];

    known
        .iter()
        .find(|(theirs, _)| message.contains(theirs))
        .map_or_else(|| sentence(message), |(_, ours)| (*ours).to_owned())
}

fn sentence(message: &str) -> String {
    let mut letters = message.chars();
    let is_name = message.split_once(": ").is_some_and(|(name, _)| !name.contains(' '));
    match letters.next() {
        Some(first) if !is_name => first.to_uppercase().chain(letters).collect(),
        _ => message.to_owned(),
    }
}

/// Where the setting an error is about stands: the quoted value, else its service.
fn line_of(text: &str, value: &str) -> Option<usize> {
    let (service, rest) = value.split_once(": ")?;
    let service = service_line(text, service)?;
    let quoted = rest.split('`').nth(1).filter(|quoted| !quoted.is_empty());
    let line_with = |part: &str| {
        text.lines()
            .enumerate()
            .skip(service)
            .find(|(_, line)| line.contains(part))
            .map(|(at, _)| at + 1)
    };
    // A mount's `./web:` before the `./web` of a build above it.
    let found = quoted.and_then(|quoted| line_with(&format!("{quoted}:")).or_else(|| line_with(quoted)));

    found.or(Some(service))
}

fn service_line(text: &str, service: &str) -> Option<usize> {
    let mut lines = text
        .lines()
        .enumerate()
        .skip_while(|(_, line)| !line.starts_with("services:"));
    lines.next()?;

    lines
        .take_while(|(_, line)| line.is_empty() || line.starts_with([' ', '#', '\r']))
        .find(|(_, line)| {
            let key = line.trim_start().split(':').next().unwrap_or_default();
            line.contains(':') && key.trim().trim_matches(['"', '\'']) == service
        })
        .map(|(at, _)| at + 1)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::Stack;

    fn said(text: &str) -> String {
        explain(&Stack::parse("s", text, &BTreeMap::new()).unwrap_err(), text)
    }

    #[test]
    fn a_mistake_is_named_with_its_line_first() {
        for (text, expected) in [
            (
                "services:\n  web:\n  image: x\n",
                "Line 2: web has no settings under it. Indent them.",
            ),
            (
                "services:\n  db:\n    image: y\n  web:\n    ports: ['80']\n",
                "Line 4: web has no image. Name one under `image:`.",
            ),
            (
                "services:\n  web:\n    build: ./data\n    volumes:\n      - ./data:/data\n",
                "Line 5: web mounts `./data` from beside the file, and the hub puts no such files on the machine. \
                 Use a named volume or an absolute path.",
            ),
            ("volumes: {}\n", "It has no services. List them under `services:`."),
            (
                "- web\n",
                "A Compose file starts with `services:` and lists the services under it.",
            ),
        ] {
            assert_eq!(said(text), expected, "{text}");
        }
    }

    #[test]
    fn broken_yaml_is_told_in_words() {
        for (text, line, words) in [
            (
                "services:\n  web:\n    ports: ['80'\n    image: x\n",
                "Line ",
                "a comma is missing",
            ),
            ("services:\n  web:\n    image: x: y\n", "Line 3: ", "a second `:`"),
            ("services:\n  web:\n\timage: x\n", "Line 3: ", "spaces, not tabs"),
        ] {
            let said = said(text);
            assert!(said.starts_with(line) && said.contains(words), "{text}: {said}");
        }
    }
}
