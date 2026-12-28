//! The labels the hub puts on containers, and the ones a person writes into a Compose file.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_norway::Value;

use crate::compose::{interpolate, pairs, scalar};

/// The stack a container, volume or network belongs to.
pub const STACK_LABEL: &str = "rizzy.stack";
/// The Compose service a container runs.
pub const SERVICE_LABEL: &str = "rizzy.service";
/// The standalone database a container runs.
pub const DATABASE_LABEL: &str = "rizzy.database";
/// The volume a short-lived helper container works on.
pub const HELPER_LABEL: &str = "rizzy.helper";
/// On the volume a build reads its copy of the repository from. The name alone doesn't tell: a
/// Compose file's own volume `source` has the same one.
pub const SOURCE_LABEL: &str = "rizzy.source";

/// Written by the hub alone. In a Compose file they are ignored.
pub const RESERVED: [&str; 4] = [STACK_LABEL, SERVICE_LABEL, DATABASE_LABEL, HELPER_LABEL];

/// The start of the name of a helper that works on a volume's files.
pub(crate) const FILES_HELPER: &str = "rizzy-hub-files-";
/// The start of the name of a helper with a volume's shell.
pub(crate) const SHELL_HELPER: &str = "rizzy-hub-volume-";

/// The start of the name of a helper of the hub's own work on a volume, such as a backup or a restore,
/// which `Containers::close_files` leaves alone.
pub(crate) const WORK_HELPER: &str = "rizzy-hub-work-";

/// A new name for a helper. `hubs_part` knows it by `rizzy-hub-`.
pub(crate) fn helper_name(start: &str) -> String {
    format!("{start}{}", crate::hex(HELPER_BYTES))
}

const HELPER_BYTES: usize = 8;

/// Whether a container is one of the hub's helpers. The label alone doesn't tell: a container has the
/// labels of its image too, and an image can be made from a helper. So it needs a name that only
/// `helper_name` makes; one of a service or a database never ends in such a number.
pub fn is_helper(name: &str, labels: &BTreeMap<String, String>) -> bool {
    let number = [FILES_HELPER, SHELL_HELPER, WORK_HELPER]
        .iter()
        .find_map(|start| name.strip_prefix(start));

    labels.contains_key(HELPER_LABEL)
        && number.is_some_and(|number| {
            number.len() == 2 * HELPER_BYTES && number.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

pub const NAME_LABEL: &str = "rizzy.name";
pub const ICON_LABEL: &str = "rizzy.icon";
pub const UPDATE_LABEL: &str = "rizzy.update";
pub const URL_LABEL: &str = "rizzy.url";
pub const GROUP_LABEL: &str = "rizzy.group";

/// The hub's own first, then Homepage's.
const NAME_LABELS: [&str; 2] = [NAME_LABEL, "homepage.name"];
const ICON_LABELS: [&str; 2] = [ICON_LABEL, "homepage.icon"];

const LONGEST_NAME: usize = 60;
/// As long as a link may be in the hub's own forms.
const LONGEST_ICON: usize = 2000;

/// What is shown in place of a container's raw name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Display {
    pub name: Option<String>,
    /// As it was written: a hub icon, `brand:…`, a link or a file.
    pub icon: Option<String>,
    /// The logo of what it runs, for when `icon` can't be drawn. No label says it: whoever knows
    /// the image fills it in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
}

impl Display {
    /// Reads the hub's labels, else Homepage's.
    pub fn of<'a>(labels: impl Iterator<Item = (&'a str, &'a str)>) -> Self {
        let labels: BTreeMap<&str, &str> = labels.collect();
        let first = |keys: [&str; 2]| {
            keys.iter()
                .filter_map(|key| labels.get(key))
                .map(|value| value.chars().filter(|c| !c.is_control()).collect::<String>())
                .map(|value| value.trim().to_owned())
                .find(|value| !value.is_empty())
        };

        Self {
            name: first(NAME_LABELS).map(|name| {
                name.chars()
                    .take(LONGEST_NAME)
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            }),
            icon: first(ICON_LABELS).filter(|icon| icon.len() <= LONGEST_ICON),
            logo: None,
        }
    }
}

/// The display of every Compose service in a file, as the labels of its container will say it once
/// `env` is filled in. The rest of the file is not validated. A service whose label can't be filled
/// in is left out. Empty for a file that isn't YAML.
pub fn displays_in(compose: &str, env: &BTreeMap<String, String>) -> BTreeMap<String, Display> {
    written_in(compose)
        .into_iter()
        .filter_map(|(service, labels)| {
            let labels: Vec<(String, String)> = labels
                .into_iter()
                .map(|(key, value)| Some((key, interpolate(&value, env, &mut Vec::new()).ok()?)))
                .collect::<Option<_>>()?;
            let display = Display::of(labels.iter().map(|(key, value)| (key.as_str(), value.as_str())));

            Some((service, display))
        })
        .collect()
}

/// Whether a name or an icon in a file depends on its variables.
pub fn displays_vary(compose: &str) -> bool {
    written_in(compose)
        .iter()
        .flat_map(|(_, labels)| labels)
        .any(|(_, value)| value.replace("$$", "").contains('$'))
}

/// The labels a `Display` is read from, by Compose service, as they stand in the file.
fn written_in(compose: &str) -> Vec<(String, Vec<(String, String)>)> {
    let Ok(root) = serde_norway::from_str::<Value>(compose) else {
        return Vec::new();
    };

    root.get("services")
        .and_then(Value::as_mapping)
        .into_iter()
        .flatten()
        .filter_map(|(name, service)| {
            let mut labels = pairs(service.get("labels"));
            labels.retain(|(key, _)| NAME_LABELS.contains(&key.as_str()) || ICON_LABELS.contains(&key.as_str()));

            Some((scalar(name)?, labels))
        })
        .collect()
}

/// Which newer images a container asks for by itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Update {
    #[default]
    Off,
    /// Whatever its tag points at now.
    SameTag,
    /// That, and newer patch versions of a full version number.
    Patch,
}

impl Update {
    /// What to write into the label; an app that doesn't update itself has none.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::SameTag => Some("true"),
            Self::Patch => Some("patch"),
        }
    }
}

/// What `rizzy.update` says. Anything unknown is off.
pub fn wants_update(value: Option<&str>) -> Update {
    match value.map(str::trim) {
        Some("true") => Update::SameTag,
        Some("patch") => Update::Patch,
        _ => Update::Off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(labels: &[(&str, &str)]) -> (Option<String>, Option<String>) {
        let display = Display::of(labels.iter().copied());

        (display.name, display.icon)
    }

    #[test]
    fn a_display_is_one_short_line() {
        assert_eq!(
            display(&[
                (NAME_LABEL, " My\n\u{1b}[31mdata\u{0}base\t "),
                (ICON_LABEL, " brand:redis\r\n"),
            ]),
            (Some("My[31mdatabase".into()), Some("brand:redis".into()))
        );
        let (name, _) = display(&[(NAME_LABEL, &"Б".repeat(80))]);
        assert_eq!(name, Some("Б".repeat(60)));
        assert_eq!(display(&[(ICON_LABEL, &"x".repeat(2001))]), (None, None));
        assert_eq!(display(&[]), (None, None));
    }

    #[test]
    fn homepages_labels_fill_what_the_hubs_leave_open() {
        assert_eq!(
            display(&[
                ("homepage.name", "Old"),
                (NAME_LABEL, "New"),
                (ICON_LABEL, "  "),
                ("homepage.icon", "grafana.png"),
            ]),
            (Some("New".into()), Some("grafana.png".into()))
        );
    }

    #[test]
    fn reads_the_displays_of_a_file_that_could_not_be_deployed() {
        let displays = displays_in(
            r#"
services:
  web:
    image: ${IMAGE:?missing}
    unheard_of: true
    labels:
      rizzy.name: Shop $$
      rizzy.icon: "https://example.com/a.png"
  db:
    labels: ["rizzy.name=PostgreSQL 2", "rizzy.icon=brand:postgresql"]
  worker:
  7:
    labels: {rizzy.name: Seven}
"#,
            &BTreeMap::new(),
        );

        assert_eq!(displays.keys().collect::<Vec<_>>(), ["7", "db", "web", "worker"]);
        assert_eq!(displays["7"].name.as_deref(), Some("Seven"));
        assert_eq!(displays["web"].name.as_deref(), Some("Shop $"));
        assert_eq!(displays["web"].icon.as_deref(), Some("https://example.com/a.png"));
        assert_eq!(displays["db"].name.as_deref(), Some("PostgreSQL 2"));
        assert_eq!(displays["worker"], Display::default());
        assert!(displays_in("services: [", &BTreeMap::new()).is_empty());
        assert!(displays_in("", &BTreeMap::new()).is_empty());
    }

    #[test]
    fn a_display_has_its_variables_filled_in() {
        let file = r#"
services:
  web:
    labels: {rizzy.name: "${SITE}", rizzy.icon: "https://${HOST:-icons.lan}/a.png"}
  open:
    labels: ["rizzy.name=${UNKNOWN}", "homepage.name=Kept"]
  broken:
    labels: {rizzy.name: "${MISSING:?set it}", rizzy.icon: star}
"#;
        let displays = displays_in(file, &BTreeMap::from([("SITE".to_owned(), "Shop".to_owned())]));

        assert_eq!(displays["web"].name.as_deref(), Some("Shop"));
        assert_eq!(displays["web"].icon.as_deref(), Some("https://icons.lan/a.png"));
        assert_eq!(displays["open"].name.as_deref(), Some("Kept"));
        assert!(!displays.contains_key("broken"));

        assert!(displays_vary(file));
        assert!(!displays_vary(
            "services: {web: {image: 'nginx:${V}', labels: {rizzy.name: Shop $$, other: '${V}'}}}"
        ));
    }

    #[test]
    fn a_container_is_no_helper_because_its_image_was_made_from_one() {
        let labels = |keys: &[&str]| keys.iter().map(|key| ((*key).to_owned(), "x".to_owned())).collect();

        for start in [FILES_HELPER, SHELL_HELPER, WORK_HELPER] {
            let name = helper_name(start);
            assert!(is_helper(&name, &labels(&[HELPER_LABEL])), "{name}");
            // On an image that was made from a service's container.
            assert!(is_helper(&name, &labels(&[HELPER_LABEL, STACK_LABEL, SERVICE_LABEL])));
            assert!(!is_helper(&name, &labels(&[])));
        }
        for name in [
            "my-own",
            "wiki-ab12cd-web",
            "rizzy-hub-notes-ab12cd-web",
            "rizzy-hub-files-ab12cd-web",
            "rizzy-hub-volume-db-ab12cd",
            "rizzy-hub-files-",
        ] {
            assert!(!is_helper(name, &labels(&[HELPER_LABEL])), "{name}");
            assert!(!is_helper(name, &labels(&[HELPER_LABEL, STACK_LABEL])), "{name}");
        }
    }

    #[test]
    fn only_two_words_ask_for_updates() {
        assert_eq!(wants_update(Some("true")), Update::SameTag);
        assert_eq!(wants_update(Some("patch ")), Update::Patch);
        for off in [None, Some("false"), Some(""), Some("yes"), Some("minor")] {
            assert_eq!(wants_update(off), Update::Off, "{off:?}");
        }
        assert_eq!(serde_json::json!(Update::SameTag), "same_tag");
    }
}
