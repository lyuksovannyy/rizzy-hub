//! Whether a backup fits a service: what it was made from, held against the service as it is saved
//! now. The hub decides the level and holds a restore to it; the page only words the waiting.

use std::collections::BTreeSet;

use hub_ops::Engine;
use serde::{Deserialize, Serialize};

use crate::models::{Backup, Service};
use crate::support::backup_identity::{ArchivedVolume, Identity, Repository};
use crate::support::registry::Reference;

/// How far apart they are, and how much whoever restores has accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    None,
    /// Worth a look. A restore goes on at one's own risk.
    Slight,
    /// It is most likely the wrong backup, or its data can't be used.
    Major,
}

impl Level {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "none" => Some(Self::None),
            "slight" => Some(Self::Slight),
            "major" => Some(Self::Major),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Difference {
    pub level: Level,
    pub text: String,
}

/// What `GET /backups/{backup}/comparison` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Comparison {
    pub level: Level,
    /// The worst first.
    pub differences: Vec<Difference>,
}

impl Comparison {
    /// The differences that are as bad as the whole, as one text.
    pub fn reasons(&self) -> String {
        self.differences
            .iter()
            .filter(|difference| difference.level == self.level)
            .map(|difference| difference.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Holds a stored backup against its service. The inner error says why nothing can be restored
/// onto it.
pub async fn with_service(backup: &Backup, service: &Service) -> laravel::Result<Result<Comparison, String>> {
    let identity = Identity::of_row(backup, &[], &[]).await?;

    of(&identity, service).await
}

pub async fn of(backup: &Identity, service: &Service) -> laravel::Result<Result<Comparison, String>> {
    Ok(Identity::of_saved(service).await?.map(|saved| {
        let mut differences = compare(backup, &saved);
        differences.sort_by_key(|difference| std::cmp::Reverse(difference.level));

        Comparison {
            level: differences.first().map_or(Level::None, |worst| worst.level),
            differences,
        }
    }))
}

/// Every difference between what `backup` was made from and `service` as it is saved.
pub fn compare(backup: &Identity, service: &Identity) -> Vec<Difference> {
    let mut differences = Vec::new();
    let mut add = |level, text: String| differences.push(Difference { level, text });
    let (from, name) = (&backup.service.name, &service.service.name);
    let is_same_service = backup.service.uuid == service.service.uuid;

    if !is_same_service {
        match origin_of(backup, service) {
            Some(origin) => add(
                Level::Slight,
                format!(
                    "This is a backup of {from}, made from the same {origin}.{}",
                    passwords(backup)
                ),
            ),
            None => add(
                Level::Major,
                format!(
                    "This is a backup of {from}, not of {name}. Restoring it replaces the data of {name} with that \
                     of {from}."
                ),
            ),
        }
    }
    if backup.legacy {
        add(
            Level::Slight,
            "It is from before the hub kept what a backup belongs to, so only its volumes could be compared.".into(),
        );
    }

    if service.volumes.is_empty() {
        add(
            Level::Major,
            format!("{name} declares no named volume, so nothing would use what is restored."),
        );
    } else {
        let is_in = |volumes: &[ArchivedVolume], name: &str| volumes.iter().any(|volume| volume.name == name);
        for volume in backup.volumes.iter().filter(|v| !is_in(&service.volumes, &v.name)) {
            add(
                Level::Major,
                format!(
                    "The backup has the volume `{}`, which this service doesn't declare. It would be restored, but \
                     nothing uses it.",
                    volume.name
                ),
            );
        }
        for volume in service.volumes.iter().filter(|v| !is_in(&backup.volumes, &v.name)) {
            add(
                Level::Major,
                format!(
                    "This service has the volume `{}`, which isn't in the backup. It keeps what it holds now.",
                    volume.name
                ),
            );
        }
        for volume in &backup.volumes {
            if let Some(present) = service.volumes.iter().find(|present| present.name == volume.name)
                && let Some((level, text)) = used_differently(backup, volume, service, present)
            {
                add(level, text);
            }
        }
    }

    let is_same_file = !backup.legacy && backup.compose.sha256 == service.compose.sha256;
    if backup.legacy || (is_same_service && is_same_file) {
        return differences;
    }
    if is_same_service {
        add(
            Level::Slight,
            "The Compose file is not the one this backup was made with.".into(),
        );
    }
    if let Some(text) = moved(backup.git.as_ref(), service.git.as_ref(), is_same_service) {
        add(Level::Slight, text);
    }
    let missing: Vec<&str> = backup
        .variables
        .iter()
        .filter(|variable| !service.variables.contains(variable))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        add(
            Level::Slight,
            format!(
                "{name} doesn't have these variables of the backup's service: {}.",
                listed(&missing)
            ),
        );
    }

    differences
}

/// What two services were both made from, if anything.
fn origin_of(backup: &Identity, service: &Identity) -> Option<&'static str> {
    if backup.legacy {
        return None;
    }
    if let (Some(theirs), Some(ours)) = (&backup.git, &service.git)
        && address(&theirs.url) == address(&ours.url)
        && theirs.path == ours.path
    {
        return Some("repository");
    }

    (backup.compose.sha256 == service.compose.sha256).then_some("Compose file")
}

/// A repository's address without what doesn't tell two apart.
fn address(url: &str) -> String {
    url.trim_end_matches('/').trim_end_matches(".git").to_lowercase()
}

/// A database keeps the passwords it was made with, whatever the new service's variables say.
fn passwords(backup: &Identity) -> String {
    let has_database = backup.images.values().any(|image| Engine::detect(image).is_some());
    if !has_database {
        return String::new();
    }
    let passwords: Vec<&str> = backup
        .variables
        .iter()
        .filter(|variable| variable.to_uppercase().contains("PASS"))
        .map(String::as_str)
        .collect();
    let which = match passwords.as_slice() {
        [] => "its variables".to_owned(),
        passwords => listed(passwords),
    };

    format!(" Its databases keep the passwords they had: compare {which} with the old service.")
}

/// What uses a volume: the image without its tag, and where it is mounted.
struct User<'a> {
    image: &'a str,
    target: &'a str,
}

fn users<'a>(identity: &'a Identity, volume: &'a ArchivedVolume) -> Vec<User<'a>> {
    volume
        .used_by
        .iter()
        .map(|user| User {
            image: identity.images.get(&user.service).map_or("", String::as_str),
            target: user.target.as_str(),
        })
        .collect()
}

/// What a volume both have is used for, when that isn't the same.
fn used_differently(
    backup: &Identity,
    volume: &ArchivedVolume,
    service: &Identity,
    present: &ArchivedVolume,
) -> Option<(Level, String)> {
    let (theirs, ours) = (users(backup, volume), users(service, present));
    let name = &volume.name;
    if theirs.is_empty() || ours.is_empty() {
        return None;
    }

    let database = |users: &[User]| {
        users.iter().find_map(|user| {
            let version = Reference::parse(user.image).and_then(|image| image.tag);
            Some((Engine::detect(user.image)?, version.unwrap_or_else(|| "latest".into())))
        })
    };
    if let (Some((their_engine, their_version)), Some((our_engine, our_version))) = (database(&theirs), database(&ours))
    {
        let written = format!(
            "The volume `{name}` was written by {} {their_version}, and this service runs {} {our_version} on it",
            their_engine.label(),
            our_engine.label()
        );
        if their_engine != our_engine {
            return Some((Level::Major, format!("{written}, which can't read it.")));
        }
        if their_version == our_version {
            return None;
        }
        let same_line = their_engine.data_line(&their_version) == our_engine.data_line(&our_version);
        return Some(match same_line {
            true => (Level::Slight, format!("{written}.")),
            false => (
                Level::Major,
                format!("{written}. Another major version may not start on it."),
            ),
        });
    }

    let images = |identity: &Identity, users: &[User]| -> BTreeSet<String> {
        users.iter().map(|user| image_name(identity, user.image)).collect()
    };
    let targets = |users: &[User]| -> BTreeSet<String> { users.iter().map(|user| user.target.to_owned()).collect() };
    let (their_images, our_images) = (images(backup, &theirs), images(service, &ours));
    let (their_targets, our_targets) = (targets(&theirs), targets(&ours));
    let (their_places, our_places) = (joined(&their_targets), joined(&our_targets));
    let is_same_place = !their_targets.is_disjoint(&our_targets);
    if !their_images.is_disjoint(&our_images) {
        if is_same_place {
            return None;
        }
        return Some((
            Level::Slight,
            format!("The volume `{name}` was mounted at {their_places}, and is at {our_places} in this service."),
        ));
    }

    if is_same_place {
        let text = format!(
            "The volume `{name}` was written by {}, and in this service it belongs to {}",
            joined(&their_images),
            joined(&our_images)
        );
        // Files of a database are of use to that database alone.
        return Some(match database(&theirs).is_some() != database(&ours).is_some() {
            true => (Level::Major, format!("{text}, which may not be able to read it.")),
            false => (Level::Slight, format!("{text}.")),
        });
    }

    Some((
        Level::Major,
        format!(
            "The volume `{name}` belonged to {} at {their_places}. In this service it belongs to {} at {our_places}.",
            joined(&their_images),
            joined(&our_images)
        ),
    ))
}

/// An image without its tag. One built for a service carries the service's own name, which says nothing
/// about what is in it.
fn image_name(identity: &Identity, image: &str) -> String {
    let name = without_tag(image);

    match name.strip_prefix(&format!("localhost/{}-", identity.service.app_name)) {
        Some(service) => format!("the image built for {service}"),
        None => name,
    }
}

fn without_tag(image: &str) -> String {
    let image = image.split('@').next().unwrap_or(image);

    match image.rsplit_once(':') {
        Some((name, tag)) if !tag.contains('/') => name,
        _ => image,
    }
    .trim_start_matches("docker.io/")
    .trim_start_matches("library/")
    .to_owned()
}

fn joined(names: &BTreeSet<String>) -> String {
    names.iter().map(String::as_str).collect::<Vec<_>>().join(" and ")
}

/// How the repository differs, in one sentence. Another service of the same Compose file may well
/// have another one, or none.
fn moved(theirs: Option<&Repository>, ours: Option<&Repository>, is_same_service: bool) -> Option<String> {
    match (theirs, ours) {
        (Some(theirs), Some(ours)) if address(&theirs.url) == address(&ours.url) => {
            let mut changes = Vec::new();
            if theirs.path != ours.path {
                changes.push(format!("the file was {} and is {} now", theirs.path, ours.path));
            }
            if theirs.branch != ours.branch {
                changes.push(format!("the branch was {} and is {} now", theirs.branch, ours.branch));
            }
            (!changes.is_empty()).then(|| format!("The repository is the same, but {}.", changes.join(", and ")))
        }
        _ if !is_same_service => None,
        (Some(theirs), Some(ours)) => Some(format!("It came from {}, and now from {}.", theirs.url, ours.url)),
        (Some(theirs), None) => Some(format!(
            "It came from {}, and now from a Compose file written by hand.",
            theirs.url
        )),
        (None, Some(ours)) => Some(format!("This service deploys from {} now.", ours.url)),
        (None, None) => None,
    }
}

fn listed(names: &[&str]) -> String {
    const MOST: usize = 8;
    match names.len().checked_sub(MOST) {
        Some(more @ 1..) => format!("{} and {more} more", names[..MOST].join(", ")),
        _ => names.join(", "),
    }
}

#[cfg(test)]
mod tests {
    use hub_ops::Stack;
    use laravel::time::Timestamp;

    use super::*;
    use crate::support::backup_identity::{ComposeFile, FORMAT, Origin, Use};

    const WIKI: &str = "services:\n  db:\n    image: docker.io/library/mariadb:11.8.5\n    volumes: ['data:/var/lib/mysql']\nvolumes:\n  data:\n";

    /// A service made from this file. `uuid` tells services apart.
    fn made_from(uuid: &str, compose: &str) -> Identity {
        let stack = Stack::parse("app", compose, &Default::default()).unwrap();
        let volumes = stack
            .backed_up_volumes()
            .iter()
            .map(|volume| ArchivedVolume {
                name: stack.logical_name(volume).unwrap().to_owned(),
                file: String::new(),
                size: 0,
                used_by: stack
                    .volumes
                    .iter()
                    .filter(|mount| mount.source == *volume)
                    .map(|mount| Use {
                        service: mount.service.clone(),
                        target: mount.target.clone(),
                    })
                    .collect(),
            })
            .collect();

        Identity {
            format: FORMAT,
            service: Origin {
                uuid: uuid.into(),
                name: uuid.into(),
                app_name: "app".into(),
                project: "Lab".into(),
            },
            compose: ComposeFile { sha256: compose.into() },
            git: None,
            volumes,
            databases: Vec::new(),
            images: stack
                .services
                .iter()
                .map(|service| (service.name.clone(), service.image.clone()))
                .collect(),
            variables: vec!["DB_PASSWORD".into()],
            created_at: Timestamp::UNIX_EPOCH,
            legacy: false,
        }
    }

    fn from_git(mut identity: Identity, url: &str, branch: &str, path: &str) -> Identity {
        identity.git = Some(Repository {
            url: url.into(),
            branch: branch.into(),
            path: path.into(),
            commit: Some("c0ffee".into()),
        });
        identity
    }

    /// The level of the whole and all that is said.
    fn held(backup: &Identity, service: &Identity) -> (Level, String) {
        let differences = compare(backup, service);
        let level = differences.iter().map(|d| d.level).max().unwrap_or(Level::None);
        let texts: Vec<String> = differences.into_iter().map(|difference| difference.text).collect();

        (level, texts.join("\n"))
    }

    #[track_caller]
    fn assert_held(backup: &Identity, service: &Identity, level: Level, says: &str) {
        let (found, texts) = held(backup, service);
        assert_eq!(found, level, "{texts}");
        assert!(texts.contains(says), "{texts}");
    }

    #[test]
    fn two_hand_written_files_that_both_call_their_volume_data_are_told_apart() {
        let shop = made_from("Shop", &WIKI.replace("db:", "store:"));
        assert_held(
            &shop,
            &made_from("Wiki", WIKI),
            Level::Major,
            "This is a backup of Shop, not of Wiki. Restoring it replaces the data of Wiki with that of Shop.",
        );
    }

    #[test]
    fn the_same_service_and_file_fit_whatever_the_commit() {
        let backup = from_git(
            made_from("Wiki", WIKI),
            "https://git.lan/me/wiki",
            "main",
            "compose.yaml",
        );
        let mut now = backup.clone();
        now.git.as_mut().unwrap().commit = Some("facade".into());

        assert_eq!(held(&backup, &now), (Level::None, String::new()));
    }

    #[test]
    fn a_volume_only_one_side_has_is_a_major_difference() {
        let two = made_from(
            "Wiki",
            "services:\n  db:\n    image: docker.io/library/mariadb:11.8.5\n    volumes: ['data:/var/lib/mysql', 'uploads:/uploads']\nvolumes:\n  data:\n  uploads:\n",
        );
        let one = made_from("Wiki", WIKI);

        assert_held(
            &two,
            &one,
            Level::Major,
            "The backup has the volume `uploads`, which this service doesn't declare. It would be restored, but nothing uses it.",
        );
        assert_held(
            &one,
            &two,
            Level::Major,
            "This service has the volume `uploads`, which isn't in the backup. It keeps what it holds now.",
        );
    }

    #[test]
    fn a_database_reads_only_what_its_own_kind_wrote() {
        let backup = made_from("Wiki", WIKI);
        let with = |image: &str| made_from("Wiki", &WIKI.replace("mariadb:11.8.5", image));

        assert_held(
            &backup,
            &with("postgres:18.1"),
            Level::Major,
            "was written by MariaDB 11.8.5, and this service runs PostgreSQL 18.1 on it, which can't read it.",
        );
        assert_held(
            &backup,
            &with("mariadb:10.11.2"),
            Level::Major,
            "Another major version may not start on it.",
        );
        assert_held(&backup, &with("mariadb"), Level::Major, "MariaDB latest");
        assert_held(&backup, &with("mariadb:11.8.10"), Level::Slight, "MariaDB 11.8.10");
    }

    #[test]
    fn a_volume_for_another_image_at_another_place_is_a_major_difference() {
        let app = |image: &str, target: &str| {
            made_from(
                "Wiki",
                &format!("services:\n  a:\n    image: {image}\n    volumes: ['data:{target}']\nvolumes:\n  data:\n"),
            )
        };
        let backup = app("docker.io/library/nginx:1.27", "/html");

        assert_held(
            &backup,
            &app("ghcr.io/me/app:2", "/data"),
            Level::Major,
            "belonged to nginx at /html. In this service it belongs to ghcr.io/me/app at /data.",
        );
        assert_held(
            &backup,
            &app("nginx:1.29", "/srv"),
            Level::Slight,
            "was mounted at /html, and is at /srv in this service.",
        );
        assert_held(
            &backup,
            &app("ghcr.io/me/app:2", "/html"),
            Level::Slight,
            "was written by nginx, and in this service it belongs to ghcr.io/me/app.",
        );
        let redis = app("redis:8", "/html");
        let says = "`data` was written by redis, and in this service it belongs to nginx, which may not be able";
        assert_held(&redis, &backup, Level::Major, says);
        assert_held(&backup, &redis, Level::Major, "in this service it belongs to redis");
    }

    #[test]
    fn an_image_built_for_each_of_two_services_is_the_same() {
        let built = |uuid: &str, app_name: &str| {
            let mut made = made_from(uuid, WIKI);
            made.service.app_name = app_name.into();
            made.images
                .insert("db".into(), format!("localhost/{app_name}-db:latest"));
            made
        };
        let (level, texts) = held(&built("Shop", "shop-1"), &built("Wiki", "wiki-2"));

        assert_eq!(level, Level::Slight);
        assert!(!texts.contains("volume"), "{texts}");
    }

    #[test]
    fn a_service_without_volumes_has_no_use_for_a_backup() {
        let empty = made_from("Wiki", "services:\n  web:\n    image: nginx\n");
        let (level, texts) = held(&made_from("Wiki", WIKI), &empty);

        assert_eq!(level, Level::Major);
        assert!(
            texts.starts_with("Wiki declares no named volume, so nothing would use what is restored."),
            "{texts}"
        );
    }

    #[test]
    fn another_service_of_the_same_origin_keeps_its_old_passwords() {
        let backup = made_from("Shop", WIKI);
        let says = "Its databases keep the passwords they had: compare DB_PASSWORD with the old service.";
        assert_held(&backup, &made_from("Wiki", WIKI), Level::Slight, says);

        let theirs = from_git(backup, "https://Git.lan/me/shop.git", "main", "compose.yaml");
        let later = WIKI.replace("11.8.5", "11.8.6");
        let ours = from_git(
            made_from("Wiki", &later),
            "https://git.lan/me/shop/",
            "main",
            "compose.yaml",
        );
        assert_held(&theirs, &ours, Level::Slight, "made from the same repository");
        let other_file = from_git(
            made_from("Wiki", &later),
            "https://git.lan/me/shop",
            "main",
            "prod/compose.yaml",
        );
        assert_held(&theirs, &other_file, Level::Major, "not of Wiki");
        assert_held(&theirs, &made_from("Wiki", &later), Level::Major, "not of Wiki");
    }

    #[test]
    fn a_changed_file_repository_or_set_of_variables_is_a_slight_difference() {
        let backup = from_git(
            made_from("Wiki", WIKI),
            "https://git.lan/me/wiki",
            "main",
            "compose.yaml",
        );
        let changed = WIKI.to_owned() + "# more\n";
        let now = |url: &str, branch: &str, path: &str| from_git(made_from("Wiki", &changed), url, branch, path);

        assert_held(
            &backup,
            &now("https://git.lan/me/wiki", "main", "compose.yaml"),
            Level::Slight,
            "The Compose file is not the one this backup was made with.",
        );
        assert_held(
            &backup,
            &now("https://git.lan/me/other", "main", "compose.yaml"),
            Level::Slight,
            "It came from https://git.lan/me/wiki, and now from https://git.lan/me/other.",
        );
        assert_held(
            &backup,
            &now("https://git.lan/me/wiki", "next", "compose.yaml"),
            Level::Slight,
            "the branch was main and is next now",
        );
        assert_held(
            &backup,
            &now("https://git.lan/me/wiki", "main", "prod.yaml"),
            Level::Slight,
            "the file was compose.yaml and is prod.yaml now",
        );
        assert_held(
            &backup,
            &made_from("Wiki", &changed),
            Level::Slight,
            "now from a Compose file written by hand",
        );
        let mut bare = made_from("Wiki", &changed);
        bare.variables.clear();
        assert_held(
            &backup,
            &bare,
            Level::Slight,
            "Wiki doesn't have these variables of the backup's service: DB_PASSWORD.",
        );
    }

    #[test]
    fn a_backup_without_an_identifier_is_compared_by_its_volumes() {
        let bare = |uuid: &str, volume: &str| Identity {
            volumes: vec![ArchivedVolume {
                name: volume.into(),
                file: String::new(),
                size: 0,
                used_by: Vec::new(),
            }],
            images: Default::default(),
            variables: Vec::new(),
            compose: ComposeFile { sha256: String::new() },
            legacy: true,
            ..made_from(uuid, WIKI)
        };
        let now = made_from("Wiki", WIKI);

        assert_held(
            &bare("Wiki", "data"),
            &now,
            Level::Slight,
            "It is from before the hub kept what a backup belongs to",
        );
        assert_held(
            &bare("Wiki", "old"),
            &now,
            Level::Major,
            "The backup has the volume `old`",
        );
        assert_held(
            &bare("Shop", "data"),
            &now,
            Level::Major,
            "This is a backup of Shop, not of Wiki.",
        );
    }
}
