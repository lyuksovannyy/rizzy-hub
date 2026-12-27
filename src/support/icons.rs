//! The one way an icon is written, in an `icon` column and in the label `rizzy.icon`.

/// Checks the shape of an icon: `servers`, `brand:redis`, a link, and with `files` also
/// `repo:assets/icon.png` and `container:/data/icon.png`. Whether an icon of that name exists is
/// the browser's business. `parseIcon` in `resources/js/lib/entityIcon.ts` is its twin; both are
/// tested with `tests/fixtures/icons.json`.
pub fn check(value: &str, files: bool) -> Result<(), &'static str> {
    if let Some(brand) = value.strip_prefix("brand:") {
        let valid = (1..=40).contains(&brand.len())
            && brand
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-');
        return valid
            .then_some(())
            .ok_or("Write a brand in small letters, like brand:redis.");
    }
    if value.starts_with("https://") || value.starts_with("http://") {
        return is_link(value)
            .then_some(())
            .ok_or("Type the whole address of the image, without a user name or password in it.");
    }

    let file = match (value.strip_prefix("repo:"), value.strip_prefix("container:")) {
        (Some(path), _) => Some(!path.starts_with('/') && is_file(path)),
        (_, Some(path)) => Some(path.starts_with('/') && is_file(path)),
        _ => None,
    };
    match file {
        Some(_) if !files => Err("Only a container can take its icon from a file. Use an image link here."),
        Some(true) => Ok(()),
        Some(false) => Err("Write repo:path in the repository, or container:/path in the container, without .."),
        None if is_hub_icon(value) => Ok(()),
        None if files => {
            Err("Pick an icon, or write brand:name, an https:// link, repo:path or container:/path to an image.")
        }
        None => Err("Pick an icon, or type a link that starts with https:// or http://."),
    }
}

fn is_hub_icon(value: &str) -> bool {
    value.len() <= 40
        && value.starts_with(|c: char| c.is_ascii_alphabetic())
        && value.bytes().all(|c| c.is_ascii_alphanumeric())
}

fn is_link(value: &str) -> bool {
    // A parser takes line breaks out and escapes spaces instead of refusing them.
    !value.contains(|c: char| c.is_control() || c.is_whitespace())
        && url::Url::parse(value).is_ok_and(|url| url.username().is_empty() && url.password().is_none())
}

fn is_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();

    !path.contains(|c: char| c.is_control()) && !matches!(name, "" | ".") && !path.split('/').any(|part| part == "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shapes_of_an_icon() {
        #[derive(serde::Deserialize)]
        struct Case {
            value: String,
            /// `everywhere`, `files` or `never`.
            allowed: String,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../tests/fixtures/icons.json")).unwrap();

        for Case { value, allowed } in cases {
            assert_eq!(check(&value, false).is_ok(), allowed == "everywhere", "{value:?}");
            assert_eq!(check(&value, true).is_ok(), allowed != "never", "{value:?} as a label");
        }
    }
}
