//! Changes one thing in a Compose file as text. Every line outside the change keeps its bytes:
//! comments, order, quoting and line ends belong to the person.
//!
//! No edit is trusted. The file is parsed before and after, and unless the intended value is the
//! only difference, the edit is refused in words for the user.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use serde::Serialize;
use serde_norway::{Mapping, Value};

use crate::compose::{declared_volumes, interpolate, pairs, port, scalar};
use crate::compose_database::Refusal;
use crate::database::is_valid_version;
use crate::labels::{ICON_LABEL, UPDATE_LABEL, displays_in, wants_update};
use crate::rollout::is_job;
use crate::{Display, Engine, Health, Stack, VolumeKind, is_valid_name, labels};

/// One Compose service as its card shows it and its form edits it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComposeBlock {
    pub service: String,
    pub image: Option<String>,
    /// The tag of `image`.
    pub version: Option<String>,
    /// Whether its image is built from the repository.
    pub built: bool,
    pub display: Display,
    /// The hub's own label as it stands in the file, for editing.
    pub icon: Option<String>,
    /// The key of the database engine it runs.
    pub engine: Option<&'static str>,
    pub update: labels::Update,
    pub ports: Vec<String>,
    pub volumes: Vec<BlockVolume>,
    /// What the file says about a health check.
    pub check: BlockCheck,
    /// A check to start from, indented for the end of `text`. None when it has one, needs none, or
    /// is a database, which "Add database" gives the right one.
    pub check_example: Option<String>,
    /// Its piece of the file, from its name on. Empty when `reason` says why it has none.
    pub text: String,
    /// Why its version can't be changed here.
    pub version_reason: Option<String>,
    /// Why the hub can't update it by itself.
    pub update_reason: Option<String>,
    /// Why it can only be edited in the full text.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockCheck {
    /// Also one the parser refuses, which it says elsewhere.
    InFile,
    Off,
    /// Its `healthcheck:` names no test, so it counts for nothing.
    NoTest,
    Missing,
    /// It is a job: what counts is that it ends.
    NotNeeded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockVolume {
    pub kind: VolumeKind,
    /// What the Compose file calls it, or the path on the machine.
    pub name: String,
    /// What the engine calls one from outside the file.
    pub external: Option<String>,
    pub target: String,
    pub read_only: bool,
    /// Why it can only be taken away in the full text.
    pub reason: Option<String>,
}

/// The piece of the file that describes `service`, from its name on, without its outer indent.
pub fn block(text: &str, service: &str) -> Result<String, Refusal> {
    parse(text)?;
    let file = Lines::of(text);

    Ok(file.block(&file.service(service)?))
}

/// Puts `block` in the place of what `block()` answers for `service`.
pub fn replace_block(text: &str, service: &str, block: &str) -> Result<String, Refusal> {
    let before = parse(text)?;
    let mut file = Lines::of(text);
    let place = file.service(service)?;

    let new: Vec<&str> = block.trim_end().lines().collect();
    let mut content = new.iter().filter(|line| is_content(line));
    if !content
        .next()
        .and_then(|line| Key::of(line))
        .is_some_and(|key| key.at == 0 && key.name == service)
    {
        return Err(format!(
            "Keep `{service}:` as the first line. A service is renamed in the full text."
        ));
    }
    // A list may stand as far left as the key it belongs to, but not as far as the service.
    if content.any(|line| indent(line) == 0) {
        return Err(format!("Indent everything below `{service}:`."));
    }

    let old = file.block(&place);
    let old: Vec<&str> = old.lines().collect();
    let same_start = old.iter().zip(&new).take_while(|(old, new)| old == new).count();
    let left = old.len().min(new.len()) - same_start;
    let same_end = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(left)
        .take_while(|(old, new)| old == new)
        .count();
    if same_start == old.len() && old.len() == new.len() {
        return Ok(text.to_owned());
    }
    let changed = new[same_start..new.len() - same_end]
        .iter()
        .map(|line| match line.trim().is_empty() {
            true => String::new(),
            false => pad(place.indent) + line,
        })
        .collect();
    file.replace(place.at + same_start..place.end - same_end, changed);

    let after = file.text();
    let written = parse_result(&after)?
        .get("services")
        .and_then(|services| services.get(service))
        .cloned()
        .unwrap_or(Value::Null);
    accept(before, after, |root| {
        *entry(root, &["services", service]) = written;
    })
}

/// Sets a label of a service in the style its labels are written in, or takes it away.
pub fn set_label(text: &str, service: &str, label: &str, value: Option<&str>) -> Result<String, Refusal> {
    let before = parse(text)?;
    let mut file = Lines::of(text);
    let place = file.service(service)?;
    // Compose reads a dollar as a variable.
    let value = value.map(|value| value.replace('$', "$$"));
    let by_hand = |how: &str| format!("The labels of {service} are {how}. Change them in the full text.");

    let Some(labels) = file.held(&place, "labels", &by_hand)? else {
        let Some(value) = value else { return Ok(text.to_owned()) };
        let (key, line) = (pad(place.child), pad(place.child + place.step()));
        file.insert(
            place.end,
            vec![format!("{key}labels:"), format!("{line}{label}: {}", quoted(&value))],
        );
        return accept(before, file.text(), |root| set_pair(root, service, label, Some(&value)));
    };

    let is_list = file.dash_at(&labels).is_some();
    let mut found = Vec::new();
    if is_list {
        for item in file.items(&labels) {
            let written = item
                .value
                .as_deref()
                .ok_or_else(|| by_hand("shared through an anchor"))?;
            let (key, now) = written.split_once('=').unwrap_or((written, ""));
            if key == label {
                found.push((item.at..item.end, item.token, Some(now.to_owned())));
            }
        }
    } else {
        for (at, key) in file.children(&labels) {
            if key.name == "<<" {
                return Err(by_hand("shared through an anchor"));
            }
            if key.name == label {
                if key.value.starts_with(['&', '*']) {
                    return Err(by_hand("shared through an anchor"));
                }
                // None for text on several lines, which is never what is asked for...
                let now = decoded(&key.value);
                found.push((at..file.end_of(at), key.token, now));
            }
        }
    }

    match (found.as_slice(), value.as_deref()) {
        ([], None) => return Ok(text.to_owned()),
        ([], Some(value)) => {
            let line = match is_list {
                true => format!("- {}", quoted(&format!("{label}={value}"))),
                false => format!("{label}: {}", quoted(value)),
            };
            let depth = file.first_child(&labels).unwrap_or(place.child + place.step());
            file.insert(labels.end, vec![pad(depth) + &line]);
        }
        ([(_, _, now)], Some(value)) if now.as_deref() == Some(value) => return Ok(text.to_owned()),
        ([(lines, token, _)], Some(value)) => {
            let new = match is_list {
                true => quoted(&format!("{label}={value}")),
                false => quoted(value),
            };
            file.rewrite(lines.clone(), token.clone(), &new);
        }
        ([(lines, ..)], None) => {
            file.replace(lines.clone(), Vec::new());
            file.drop_if_empty(labels.at);
        }
        _ => {
            return Err(format!(
                "{service} has the label {label} twice. Take one out in the full text."
            ));
        }
    }

    accept(before, file.text(), |root| {
        set_pair(root, service, label, value.as_deref());
    })
}

/// Changes the tag of the service's image.
pub fn set_version(text: &str, service: &str, version: &str) -> Result<String, Refusal> {
    if !is_valid_version(version) {
        return Err(format!("`{version}` is not a version."));
    }
    let before = parse(text)?;
    let mut file = Lines::of(text);
    let place = file.service(service)?;

    let body = before.get("services").and_then(|services| services.get(service));
    if body.is_some_and(|body| body.get("build").is_some()) {
        return Err(BUILT.into());
    }
    let (at, key) = file
        .child(&place, "image")
        .ok_or_else(|| format!("{service} has no image."))?;
    let image = decoded(&key.value)
        .filter(|image| key.value.contains(image.as_str()))
        .ok_or_else(|| {
            format!("The image of {service} is written in a way the hub can't change. Use the full text.")
        })?;
    let new = match tag_of(&image) {
        Tag::Written(tag) if &image[tag.clone()] == version => return Ok(text.to_owned()),
        Tag::Written(tag) => format!("{}{version}", &image[..tag.start]),
        Tag::Missing => format!("{image}:{version}"),
        Tag::Fixed(reason) => return Err(reason),
    };
    file.rewrite(at..file.end_of(at), key.token, &key.value.replacen(&image, &new, 1));

    accept(before, file.text(), |root| {
        *entry(root, &["services", service, "image"]) = new.into();
    })
}

/// Mounts a named volume, and declares it under the top-level `volumes:` when the file doesn't yet.
pub fn attach_volume(
    text: &str,
    service: &str,
    volume: &str,
    target: &str,
    read_only: bool,
) -> Result<String, Refusal> {
    if !is_valid_name(volume) {
        return Err(format!(
            "`{volume}` can't be the name of a volume. Use letters, digits, dots, dashes and underscores."
        ));
    }
    let target = tidy_path(target);
    let is_path = target.starts_with('/')
        && target.len() > 1
        && !target.contains(|c: char| c == ':' || c == '$' || c.is_control())
        && !target.split('/').any(|part| part == "..");
    if !is_path {
        return Err("Give the whole path in the container, like /data.".into());
    }

    let before = parse(text)?;
    let mut file = Lines::of(text);
    let place = file.service(service)?;
    if let Some(taken) = mounts_of(&before, service).iter().find(|mount| mount.target == target) {
        return Err(match taken.source.as_str() {
            "" => format!("{service} already has an unnamed volume at {target}."),
            source => format!("{service} already has `{source}` at {target}."),
        });
    }

    let spec = format!("{volume}:{target}{}", if read_only { ":ro" } else { "" });
    let by_hand = |how: &str| format!("The volumes of {service} are {how}. Change them in the full text.");
    match file.held(&place, "volumes", &by_hand)? {
        None => file.insert(
            place.end,
            vec![
                pad(place.child) + "volumes:",
                format!("{}- {}", pad(place.child + place.step()), plain_or_quoted(&spec)),
            ],
        ),
        Some(volumes) => {
            let depth = file.first_child(&volumes).unwrap_or(place.child + place.step());
            file.insert(volumes.end, vec![format!("{}- {}", pad(depth), plain_or_quoted(&spec))]);
        }
    }

    let declared = declared_volumes(before.get("volumes")).contains_key(volume);
    if !declared {
        let name = plain_or_quoted(volume);
        match file.top_level("volumes") {
            Some(top) => {
                let depth = match file.shape(&top) {
                    Shape::Block if file.dash_at(&top).is_none() => file.first_child(&top).unwrap_or(place.indent),
                    _ => return Err(TOP_VOLUMES.into()),
                };
                file.insert(top.end, vec![format!("{}{name}:", pad(depth))]);
            }
            None => {
                let end = file.content_end();
                file.insert(end, vec!["volumes:".into(), format!("{}{name}:", pad(place.indent))]);
            }
        }
    }

    accept(before, file.text(), |root| {
        let list = entry(root, &["services", service, "volumes"]);
        if !list.is_sequence() {
            *list = Value::Sequence(Vec::new());
        }
        list.as_sequence_mut().expect("made one").push(spec.into());
        if !declared {
            *entry(root, &["volumes", volume]) = Value::Null;
        }
    })
}

/// Takes the named volume at `target` away, and its declaration when no service uses it any more.
pub fn detach_volume(text: &str, service: &str, target: &str) -> Result<String, Refusal> {
    let before = parse(text)?;
    let mut file = Lines::of(text);
    let place = file.service(service)?;
    let target = tidy_path(target);

    let mounts = mounts_of(&before, service);
    let Some(index) = mounts.iter().position(|mount| mount.target == target) else {
        return Err(format!("The file has no volume of {service} written at {target}."));
    };
    let volume = mounts[index].source.clone();
    let declared = declared_volumes(before.get("volumes"));
    if let Some(reason) = fixed(&mounts[index], service, &declared) {
        return Err(reason);
    }
    let (list, items) = file.mounts(&place, service, mounts.len())?;
    file.replace(items[index].at..items[index].end, Vec::new());
    file.drop_if_empty(list.at);

    let still_used = service_names(&before)
        .iter()
        .flat_map(|name| mounts_of(&before, name).into_iter().map(move |mount| (name, mount)))
        .any(|(name, mount)| mount.source == volume && !(name == service && mount.target == target));
    let undeclare = !still_used && declared.contains_key(&volume);
    if undeclare {
        let top = file.top_level("volumes").ok_or(TOP_VOLUMES)?;
        let (at, _) = match file.shape(&top) {
            Shape::Block => file.child(&top, &volume),
            _ => None,
        }
        .ok_or(TOP_VOLUMES)?;
        let end = file.end_of(at);
        file.replace(at..end, Vec::new());
        file.drop_if_empty(top.at);
    }

    accept(before, file.text(), |root| {
        if let Some(list) = entry(root, &["services", service, "volumes"]).as_sequence_mut() {
            list.remove(index);
        }
        if undeclare && let Some(volumes) = entry(root, &["volumes"]).as_mapping_mut() {
            volumes.retain(|name, _| scalar(name).as_deref() != Some(volume.as_str()));
        }
    })
}

/// Every Compose service of the file, in its order. Empty for a file that isn't YAML. Variables
/// `env` doesn't know stay as they are written: a card is for reading, not for running.
pub fn blocks(text: &str, env: &BTreeMap<String, String>) -> Vec<ComposeBlock> {
    let Ok(root) = parse(text) else { return Vec::new() };
    let Some(services) = root.get("services").and_then(Value::as_mapping) else {
        return Vec::new();
    };
    let file = Lines::of(text);
    let displays = displays_in(text, env);
    let declared = declared_volumes(root.get("volumes"));
    let jobs = jobs_of(services, env);
    let filled = |text: String| interpolate(&text, env, &mut Vec::new()).unwrap_or(text);

    services
        .iter()
        .filter_map(|(name, body)| Some((scalar(name)?, body)))
        .map(|(service, body)| {
            let written = body.get("image").and_then(scalar);
            let built = body.get("build").is_some();
            let image = written.clone().map(filled).filter(|image| !image.is_empty());
            let labels = pairs(body.get("labels"));
            let label = |key: &str| {
                labels
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value.replace("$$", "$"))
                    .filter(|value| !value.trim().is_empty())
            };
            let place = file.service(&service);
            let written_mounts = mounts_of(&root, &service);
            let by_hand = match &place {
                Ok(place) => file.mounts(place, &service, written_mounts.len()).err(),
                Err(reason) => Some(reason.clone()),
            };
            let reasons: Vec<Option<String>> = written_mounts
                .iter()
                .map(|mount| fixed(mount, &service, &declared).or_else(|| by_hand.clone()))
                .collect();
            let mounts: Vec<Mount> = written_mounts
                .into_iter()
                .map(|mount| Mount {
                    source: filled(mount.source),
                    target: filled(mount.target),
                    read_only: mount.read_only,
                })
                .collect();
            let check = match jobs.contains(&service) {
                true => BlockCheck::NotNeeded,
                false => check_of(body, env),
            };
            let engine = image.as_deref().and_then(Engine::detect).map(Engine::key);
            let ports: Vec<String> = body
                .get("ports")
                .and_then(Value::as_sequence)
                .into_iter()
                .flatten()
                .filter_map(|entry| shown_port(entry, &filled))
                .collect();
            let check_example = match check {
                BlockCheck::InFile | BlockCheck::NotNeeded => None,
                _ if engine.is_some() => None,
                _ => place.as_ref().ok().map(|place| example_check(place.step(), &ports)),
            };
            let (text, reason) = match place {
                Ok(place) => (file.block(&place), None),
                Err(reason) => (String::new(), Some(reason)),
            };

            ComposeBlock {
                check,
                check_example,
                version: image.as_deref().and_then(version_of),
                version_reason: match (&written, built) {
                    (_, true) => Some(BUILT.into()),
                    (None, _) => Some("It has no image.".into()),
                    (Some(image), _) => match tag_of(image) {
                        Tag::Fixed(reason) => Some(reason),
                        _ => None,
                    },
                },
                update_reason: update_reason(&service, image.as_deref(), built, &mounts),
                display: displays.get(&service).cloned().unwrap_or_default(),
                icon: label(ICON_LABEL),
                engine,
                update: wants_update(label(UPDATE_LABEL).as_deref()),
                ports,
                volumes: mounts
                    .into_iter()
                    .zip(reasons)
                    .filter(|(mount, _)| !mount.source.is_empty())
                    .map(|(mount, reason)| shown_volume(mount, reason, &declared, &filled))
                    .collect(),
                service,
                image,
                built,
                text,
                reason,
            }
        })
        .collect()
}

const BUILT: &str = "Its image is built from the repository.";
const TOP_VOLUMES: &str = "The top-level `volumes:` is not written one volume per line. Change it in the full text.";

/// Asks the parser about a part of a file. The whole of a draft may not be deployable yet.
fn read_part(services: Mapping, env: &BTreeMap<String, String>) -> Option<Stack> {
    let file = Mapping::from_iter([("services".into(), services.into())]);

    Stack::parse("part", &serde_norway::to_string(&file).ok()?, env).ok()
}

/// `body` with only the keys in `keys`, and an image, which the parser asks for.
fn only(body: &Value, keys: &[&str]) -> Value {
    let kept = keys
        .iter()
        .filter_map(|key| Some(((*key).into(), body.get(key)?.clone())));

    Mapping::from_iter(kept.chain([("image".into(), "x".into())])).into()
}

/// The services that do their work once and end. Each is read by itself, with one that waits for
/// it at a time: a mistake in one service says nothing about the others.
fn jobs_of(services: &Mapping, env: &BTreeMap<String, String>) -> BTreeSet<String> {
    let is_job = |body: &Value, wait: Option<&Value>| {
        let mut part = Mapping::from_iter([("job".into(), only(body, &["restart", "ports"]))]);
        if let Some(wait) = wait {
            let depends_on = Mapping::from_iter([("job".into(), wait.clone())]);
            let waiting = Mapping::from_iter([("depends_on".into(), depends_on.into())]);
            part.insert("waiting".into(), only(&waiting.into(), &["depends_on"]));
        }

        read_part(part, env).is_some_and(|stack| {
            let job = stack.services.iter().find(|service| service.name == "job");
            job.is_some_and(|job| is_job(&stack, job))
        })
    };

    services
        .iter()
        .filter(|(name, body)| {
            let mut waits = services
                .values()
                .filter_map(|other| other.get("depends_on")?.as_mapping()?.get(*name));

            is_job(body, None) || waits.any(|wait| is_job(body, Some(wait)))
        })
        .filter_map(|(name, _)| scalar(name))
        .collect()
}

fn check_of(body: &Value, env: &BTreeMap<String, String>) -> BlockCheck {
    if body.get("healthcheck").is_none() {
        return BlockCheck::Missing;
    }
    let part = Mapping::from_iter([("part".into(), only(body, &["healthcheck"]))]);

    match read_part(part, env).map(|stack| stack.services[0].health.clone()) {
        Some(None) => BlockCheck::NoTest,
        Some(Some(Health::Disabled)) => BlockCheck::Off,
        Some(Some(Health::Check(_))) | None => BlockCheck::InFile,
    }
}

/// A check that asks for a page, as the last lines of a service whose keys are indented by `step`.
fn example_check(step: usize, ports: &[String]) -> String {
    let port = ports.iter().find_map(|port| tcp_port(port)).unwrap_or(8080);
    let (key, value) = (pad(step), pad(2 * step));

    [
        format!("{key}healthcheck:"),
        format!(r#"{value}test: ["CMD-SHELL", "wget -q --spider http://127.0.0.1:{port}/ || exit 1"]"#),
        format!("{value}interval: 10s"),
        format!("{value}timeout: 5s"),
        format!("{value}retries: 3"),
        format!("{value}start_period: 30s"),
    ]
    .join("\n")
}

/// The container's side of a published port as a card shows it, the first one of a range.
fn tcp_port(port: &str) -> Option<u16> {
    let (pair, protocol) = port.split_once('/').unwrap_or((port, "tcp"));
    let inside = pair.rsplit(':').next()?.split('-').next()?;

    inside.parse().ok().filter(|_| protocol == "tcp")
}

/// One that is no port with its variables filled in stays as it is written: what they hold may be a secret.
fn shown_port(entry: &Value, filled: &impl Fn(String) -> String) -> Option<String> {
    let written = scalar(entry);
    let mut entry = entry.clone();
    match &mut entry {
        Value::Mapping(map) => {
            for (_, value) in map.iter_mut() {
                if let Value::String(text) = value {
                    *text = filled(std::mem::take(text));
                }
            }
        }
        other => *other = filled(scalar(other)?).into(),
    }

    port(&entry).or(written)
}

fn shown_volume(
    mount: Mount,
    reason: Option<String>,
    declared: &BTreeMap<String, Option<String>>,
    filled: &impl Fn(String) -> String,
) -> BlockVolume {
    let (kind, external) = match declared.get(&mount.source) {
        _ if !is_valid_name(&mount.source) => (VolumeKind::Bind, None),
        Some(Some(external)) => (VolumeKind::External, Some(filled(external.clone()))),
        _ => (VolumeKind::Named, None),
    };

    BlockVolume {
        kind,
        name: mount.source,
        external,
        target: mount.target,
        read_only: mount.read_only,
        reason,
    }
}

/// Why the hub can't take a mount away, from how it is written.
fn fixed(mount: &Mount, service: &str, declared: &BTreeMap<String, Option<String>>) -> Option<String> {
    let Mount { source, target, .. } = mount;
    for (part, text) in [("path", target), ("source", source)] {
        if let Some(variable) = variable_in(text) {
            return Some(format!(
                "The {part} of this volume comes from the variable {variable}. Change it in the full text."
            ));
        }
    }
    if !is_valid_name(source) {
        return Some(format!(
            "What {service} has at {target} is not a named volume. Change it in the full text."
        ));
    }

    matches!(declared.get(source), Some(Some(_)))
        .then(|| format!("`{source}` belongs to something outside this file. Change it in the full text."))
}

fn update_reason(service: &str, image: Option<&str>, built: bool, mounts: &[Mount]) -> Option<String> {
    let image = match image {
        _ if built => return Some(format!("{BUILT} There is no newer one to look for.")),
        None => return Some("It has no image.".into()),
        Some(image) => image,
    };
    if image.starts_with("localhost/") {
        return Some("Its image was made on the machine, so no registry has a newer one.".into());
    }
    if image.contains('@') {
        return Some(PINNED.into());
    }

    mounts.iter().find(|mount| mount.source.is_empty()).map(|mount| {
        format!(
            "{service} keeps data in an unnamed volume at {}, which goes with the old container. Give it a name first.",
            mount.target
        )
    })
}

const PINNED: &str = "Its image is pinned to one digest.";

/// Where the tag of an image stands.
enum Tag {
    Written(Range<usize>),
    Missing,
    /// It can't be changed on its own, for this reason.
    Fixed(String),
}

/// `image` as it is written, so a colon inside `${TAG:-1.27}` is no tag.
fn tag_of(image: &str) -> Tag {
    let (mut depth, mut colon, mut variable) = (0_usize, None, None);
    for (at, c) in image.char_indices() {
        match c {
            '$' if depth == 0 => variable = Some(at),
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            '@' if depth == 0 => return Tag::Fixed(PINNED.into()),
            // What comes before is the registry or a folder in it.
            '/' if depth == 0 => (colon, variable) = (None, None),
            ':' if depth == 0 => (colon, variable) = (Some(at + 1), None),
            _ => {}
        }
    }

    match (variable, colon) {
        (Some(at), _) => {
            let name = variable_at(&image[at + 1..]);
            Tag::Fixed(format!("The version comes from the variable {name}."))
        }
        (None, Some(start)) => Tag::Written(start..image.len()),
        (None, None) => Tag::Missing,
    }
}

/// The name of the variable whose dollar stands right before `text`.
fn variable_at(text: &str) -> &str {
    let name = text.trim_start_matches('{');

    name.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or_default()
}

/// The first variable in a text. Two dollars are one that means itself.
fn variable_in(text: &str) -> Option<&str> {
    text.split("$$")
        .filter_map(|part| part.split_once('$'))
        .map(|(_, rest)| variable_at(rest))
        .find(|name| !name.is_empty())
}

fn version_of(image: &str) -> Option<String> {
    let name = image.split('@').next()?;

    match tag_of(name) {
        Tag::Written(tag) => Some(name[tag].to_owned()).filter(|tag| !tag.is_empty()),
        _ => None,
    }
}

struct Mount {
    /// Empty for a volume without a name.
    source: String,
    target: String,
    read_only: bool,
}

/// The mounts of a service as they are written, one for every entry.
fn mounts_of(root: &Value, service: &str) -> Vec<Mount> {
    root.get("services")
        .and_then(|services| services.get(service))
        .and_then(|body| body.get("volumes"))
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .map(|entry| {
            let field = |key: &str| entry.get(key).and_then(scalar).unwrap_or_default();
            let (source, target, read_only) = if entry.is_mapping() {
                let read_only = entry.get("read_only").and_then(Value::as_bool).unwrap_or(false);
                (field("source"), field("target"), read_only)
            } else {
                let spec = scalar(entry).unwrap_or_default();
                let parts = split_mount(&spec);
                match parts[..] {
                    [target] => (String::new(), target.to_owned(), false),
                    [source, target, ref options @ ..] => (
                        source.to_owned(),
                        target.to_owned(),
                        options
                            .iter()
                            .any(|options| options.split(',').any(|option| option == "ro")),
                    ),
                    [] => Default::default(),
                }
            };

            Mount {
                source,
                target: tidy_path(&target),
                read_only,
            }
        })
        .collect()
}

/// Splits `source:target:options`, but not at the colon of `${DATA:-/srv}`.
fn split_mount(spec: &str) -> Vec<&str> {
    let (mut depth, mut start, mut parts) = (0_usize, 0, Vec::new());
    for (at, c) in spec.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => {
                parts.push(&spec[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&spec[start..]);

    parts
}

fn service_names(root: &Value) -> Vec<String> {
    root.get("services")
        .and_then(Value::as_mapping)
        .into_iter()
        .flatten()
        .filter_map(|(name, _)| scalar(name))
        .collect()
}

fn tidy_path(path: &str) -> String {
    let path = path.trim();

    match path.trim_end_matches('/') {
        "" => path.to_owned(),
        tidy => tidy.to_owned(),
    }
}

fn parse(text: &str) -> Result<Value, Refusal> {
    serde_norway::from_str(text).map_err(|error| {
        let tabs = text
            .lines()
            .any(|line| line[..line.len() - line.trim_start().len()].contains('\t'));
        match tabs {
            true => "The file is indented with tabs. YAML takes only spaces there.".to_owned(),
            false => format!("The file can't be read: {error}"),
        }
    })
}

fn parse_result(text: &str) -> Result<Value, Refusal> {
    parse(text).map_err(|refusal| refusal.replacen("The file can't be read", "The file couldn't be read any more", 1))
}

/// Answers `after` if it is `before` with `change` made to it, and nothing else.
pub(crate) fn accept(mut before: Value, after: String, change: impl FnOnce(&mut Value)) -> Result<String, Refusal> {
    change(&mut before);
    let mut result = parse_result(&after)?;
    for root in [&mut before, &mut result] {
        drop_empty(root);
    }
    if before != result {
        return Err(
            "This would also change another part of the file, which shares it through an anchor or is written in \
             an unusual way. Make the change in the full text."
                .into(),
        );
    }

    Ok(after)
}

/// A `labels:` with nothing below it says the same as none.
fn drop_empty(root: &mut Value) {
    let is_empty = |value: &Value| match value {
        Value::Null => true,
        Value::Mapping(map) => map.is_empty(),
        Value::Sequence(list) => list.is_empty(),
        _ => false,
    };
    let Some(root) = root.as_mapping_mut() else { return };
    root.retain(|key, value| key != "volumes" || !is_empty(value));
    for (_, body) in root
        .get_mut("services")
        .and_then(Value::as_mapping_mut)
        .into_iter()
        .flatten()
    {
        if let Some(body) = body.as_mapping_mut() {
            body.retain(|key, value| !(key == "volumes" || key == "labels") || !is_empty(value));
        }
    }
}

/// The value at `path`, with every mapping on the way made when it is missing.
fn entry<'a>(root: &'a mut Value, path: &[&str]) -> &'a mut Value {
    path.iter().fold(root, |value, key| {
        if !value.is_mapping() {
            *value = Value::Mapping(Mapping::new());
        }
        let map = value.as_mapping_mut().expect("made one");
        // `7:` is a number to YAML and a name to Compose.
        let known = map.keys().find(|known| scalar(known).as_deref() == Some(*key)).cloned();
        map.entry(known.unwrap_or_else(|| (*key).into())).or_insert(Value::Null)
    })
}

/// Sets a label in the parsed file, in the form the labels have there.
fn set_pair(root: &mut Value, service: &str, label: &str, value: Option<&str>) {
    let labels = entry(root, &["services", service, "labels"]);
    if let Some(list) = labels.as_sequence_mut() {
        let pair = value.map(|value| Value::from(format!("{label}={value}")));
        let at = list.iter().position(|item| {
            scalar(item).is_some_and(|item| item.split_once('=').map_or(item.as_str(), |(key, _)| key) == label)
        });
        match (at, pair) {
            (Some(at), Some(pair)) => list[at] = pair,
            (Some(at), None) => {
                list.remove(at);
            }
            (None, Some(pair)) => list.push(pair),
            (None, None) => {}
        }
    } else if let Some(value) = value {
        *entry(labels, &[label]) = value.into();
    } else if let Some(map) = labels.as_mapping_mut() {
        map.retain(|key, _| key != label);
    }
}

/// How the value of a key is written.
enum Shape {
    /// On the lines below it.
    Block,
    /// On its own line.
    Inline,
    /// It has or is an anchor, an alias or a tag.
    Shared,
}

/// A key with everything below it.
pub(crate) struct Place {
    pub at: usize,
    /// After its last line that says something.
    pub end: usize,
    indent: usize,
    /// How far its keys are indented.
    child: usize,
}

impl Place {
    fn step(&self) -> usize {
        self.child - self.indent
    }
}

/// `name: value  # comment` on one line.
pub(crate) struct Key {
    /// How far it is indented.
    at: usize,
    name: String,
    /// The value as it is written on this line.
    pub value: String,
    /// Where it stands. Empty and right after the colon when there is none.
    pub token: Range<usize>,
}

impl Key {
    fn of(line: &str) -> Option<Self> {
        let at = indent(line);
        let body = &line[at..];
        let (name, after) = match body.chars().next()? {
            '"' | '\'' => {
                let end = quoted_end(body)?;
                (decoded(&body[..end])?, end)
            }
            '-' if body[1..].is_empty() || body[1..].starts_with(' ') => return None,
            '#' | '?' | '[' | '{' | '&' | '*' | '!' | '|' | '>' | '%' | '@' | '`' => return None,
            _ => {
                let end = body
                    .match_indices(':')
                    .map(|(end, _)| end)
                    .find(|end| matches!(body[end + 1..].chars().next(), None | Some(' ' | '\t')))?;
                (body[..end].trim_end().to_owned(), end)
            }
        };
        let rest = body[after..].trim_start();
        let colon = line.len() - rest.len();
        if !rest.starts_with(':') || name.contains(" #") {
            return None;
        }
        let token = token_at(line, colon + 1);

        Some(Self {
            at,
            name,
            value: line[token.clone()].to_owned(),
            token,
        })
    }
}

/// `- value  # comment`, with what belongs to it below.
pub(crate) struct Item {
    pub at: usize,
    pub end: usize,
    /// None for an alias.
    pub value: Option<String>,
    pub token: Range<usize>,
}

/// The file line by line, each with its own line end.
pub(crate) struct Lines {
    lines: Vec<String>,
    line_end: &'static str,
}

impl Lines {
    pub fn of(text: &str) -> Self {
        Self {
            lines: text.split_inclusive('\n').map(str::to_owned).collect(),
            line_end: if text.contains("\r\n") { "\r\n" } else { "\n" },
        }
    }

    pub fn text(&self) -> String {
        self.lines.concat()
    }

    pub fn count(&self) -> usize {
        self.lines.len()
    }

    pub fn set_line(&mut self, at: usize, new: &str) {
        self.replace(at..at + 1, vec![new.to_owned()]);
    }

    /// A line without its end.
    pub fn line(&self, at: usize) -> &str {
        self.lines[at].trim_end_matches(['\n', '\r'])
    }

    /// The block of a service the hub can edit by itself.
    pub fn service(&self, name: &str) -> Result<Place, Refusal> {
        let services = self
            .top_level("services")
            .filter(|services| matches!(self.shape(services), Shape::Block))
            .ok_or("The services are not written one below the other. Edit the full text.")?;
        let (at, _) = self
            .child(&services, name)
            .ok_or_else(|| format!("The file has no service {name} on a line of its own."))?;
        let place = self.place(at);

        match self.shape(&place) {
            Shape::Block => Ok(place),
            Shape::Inline => Err(format!("{name} is written on one line. Edit it in the full text.")),
            // `web: &web` names the block below for others, which the comparison looks after.
            Shape::Shared if self.first_child(&place).is_some() => Ok(place),
            Shape::Shared => Err(format!(
                "{name} is a copy of another part of the file. Edit it in the full text."
            )),
        }
    }

    pub fn services(&self) -> Vec<Place> {
        let Some(services) = self.top_level("services") else {
            return Vec::new();
        };

        self.children(&services)
            .into_iter()
            .map(|(at, _)| self.place(at))
            .collect()
    }

    /// The key `name` of a service, when what it holds is written below it.
    fn held(&self, service: &Place, name: &str, by_hand: &impl Fn(&str) -> String) -> Result<Option<Place>, Refusal> {
        let Some((at, _)) = self.child(service, name) else {
            return match self.child(service, "<<") {
                Some(_) => Err(by_hand("possibly shared through an anchor")),
                None => Ok(None),
            };
        };
        let place = self.place(at);

        match self.shape(&place) {
            Shape::Block => Ok(Some(place)),
            Shape::Inline => Err(by_hand("written on one line")),
            Shape::Shared => Err(by_hand("shared through an anchor")),
        }
    }

    /// The list of a service's volumes with its `count` entries, when they can be taken out singly.
    fn mounts(&self, service: &Place, name: &str, count: usize) -> Result<(Place, Vec<Item>), Refusal> {
        let by_hand = |how: &str| format!("The volumes of {name} are {how}. Change them in the full text.");
        let list = self
            .held(service, "volumes", &by_hand)?
            .ok_or_else(|| by_hand("shared through an anchor"))?;
        let items = self.items(&list);
        if items.len() != count {
            return Err(by_hand("written in a way the hub can't change"));
        }

        Ok((list, items))
    }

    pub fn top_level(&self, name: &str) -> Option<Place> {
        (0..self.lines.len())
            .find(|&at| Key::of(self.line(at)).is_some_and(|key| key.at == 0 && key.name == name))
            .map(|at| self.place(at))
    }

    pub fn place(&self, at: usize) -> Place {
        let own = indent(self.line(at));
        let mut place = Place {
            at,
            end: self.end_of(at),
            indent: own,
            child: own + if own == 0 { 2 } else { own },
        };
        if let Some(child) = self.first_child(&place) {
            place.child = child;
        }

        place
    }

    pub fn child(&self, place: &Place, name: &str) -> Option<(usize, Key)> {
        self.children(place).into_iter().find(|(_, key)| key.name == name)
    }

    /// The keys right below a key.
    fn children(&self, place: &Place) -> Vec<(usize, Key)> {
        let Some(depth) = self.first_child(place) else {
            return Vec::new();
        };

        (place.at + 1..place.end)
            .filter_map(|at| Some((at, Key::of(self.line(at))?)))
            .filter(|(_, key)| key.at == depth)
            .collect()
    }

    fn first_child(&self, place: &Place) -> Option<usize> {
        (place.at + 1..place.end)
            .map(|at| self.line(at))
            .find(|line| is_content(line))
            .map(indent)
    }

    /// How far a list below a key is indented.
    fn dash_at(&self, place: &Place) -> Option<usize> {
        (place.at + 1..place.end)
            .map(|at| self.line(at))
            .find(|line| is_content(line))
            .filter(|line| is_item(line))
            .map(indent)
    }

    /// The entries of a list below a key.
    pub fn items(&self, place: &Place) -> Vec<Item> {
        let Some(depth) = self.dash_at(place) else {
            return Vec::new();
        };

        (place.at + 1..place.end)
            .filter(|&at| is_item(self.line(at)) && indent(self.line(at)) == depth)
            .map(|at| {
                let token = token_at(self.line(at), depth + 1);
                Item {
                    at,
                    end: self.end_of(at),
                    value: decoded(&self.line(at)[token.clone()]),
                    token,
                }
            })
            .collect()
    }

    /// The line after the last one that belongs to the key or list entry at `at`: blank lines and
    /// comments further out than its content are left to what follows.
    fn end_of(&self, at: usize) -> usize {
        let own = indent(self.line(at));
        // A list may stand as far left as its key...
        let dashed = !is_item(self.line(at))
            && self.lines[at + 1..]
                .iter()
                .find(|line| is_content(line))
                .is_some_and(|line| indent(line) == own && is_item(line));
        let mut end = at + 1;
        for next in at + 1..self.lines.len() {
            let line = self.line(next);
            if line.trim().is_empty() {
                continue;
            }
            if indent(line) > own || dashed && indent(line) == own && is_item(line) {
                end = next + 1;
            } else if is_content(line) {
                break;
            }
        }

        end
    }

    /// After the last line that isn't blank.
    fn content_end(&self) -> usize {
        self.lines
            .iter()
            .rposition(|line| !line.trim().is_empty())
            .map_or(0, |at| at + 1)
    }

    fn shape(&self, place: &Place) -> Shape {
        match Key::of(self.line(place.at)).map(|key| key.value).unwrap_or_default() {
            value if value.is_empty() => Shape::Block,
            value if value.starts_with(['&', '*', '!']) => Shape::Shared,
            _ => Shape::Inline,
        }
    }

    fn block(&self, place: &Place) -> String {
        (place.at..place.end)
            .map(|at| {
                let line = self.line(at);
                line[indent(line).min(place.indent)..].to_owned() + "\n"
            })
            .collect()
    }

    fn replace(&mut self, range: Range<usize>, new: Vec<String>) {
        let at_the_end = range.end == self.lines.len();
        let open = at_the_end && self.lines.last().is_some_and(|line| !line.ends_with('\n'));
        // What is added below a last line without a line break must not run on in that line.
        if open
            && range.is_empty()
            && !new.is_empty()
            && let Some(last) = self.lines.last_mut()
        {
            last.push_str(self.line_end);
        }
        self.lines
            .splice(range, new.into_iter().map(|line| line + self.line_end));
        // A file that ends without a line break goes on doing so...
        if open && let Some(last) = self.lines.last_mut() {
            last.truncate(last.trim_end_matches(['\n', '\r']).len());
        }
    }

    fn insert(&mut self, at: usize, new: Vec<String>) {
        self.replace(at..at, new);
    }

    /// Writes `new` in the place of a value that begins at `token` on the first of `lines`. What
    /// follows it on that line stays when the value ended there.
    pub fn rewrite(&mut self, lines: Range<usize>, token: Range<usize>, new: &str) {
        let line = self.line(lines.start);
        let space = if line[..token.start].ends_with(' ') { "" } else { " " };
        let on_more_lines = lines.clone().skip(1).any(|at| is_content(self.line(at)));
        let (rest, end) = match on_more_lines {
            true => ("", lines.end),
            false => (&line[token.end..], lines.start + 1),
        };
        let line = format!("{}{space}{new}{rest}", &line[..token.start]);
        self.replace(lines.start..end, vec![line]);
    }

    /// Removes the key at `at` when nothing is left below it. A comment there keeps it.
    fn drop_if_empty(&mut self, at: usize) {
        if self.end_of(at) == at + 1 {
            self.replace(at..at + 1, Vec::new());
        }
    }
}

fn pad(depth: usize) -> String {
    " ".repeat(depth)
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn is_content(line: &str) -> bool {
    !matches!(line.trim_start().chars().next(), None | Some('#'))
}

fn is_item(line: &str) -> bool {
    line.trim_start()
        .strip_prefix('-')
        .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t', '\r', '\n']))
}

/// Where the value after `from` stands on its line, without spaces and comment around it.
fn token_at(line: &str, from: usize) -> Range<usize> {
    let rest = &line[from..];
    let start = from + rest.len() - rest.trim_start().len();
    let value = &line[start..];
    if value.is_empty() || value.starts_with('#') {
        return from..from;
    }
    let end = match value.chars().next() {
        Some('"' | '\'') => quoted_end(value).unwrap_or(value.len()),
        Some('[' | '{') => flow_end(value),
        _ => value.find(" #").unwrap_or(value.len()),
    };

    start..start + value[..end].trim_end().len()
}

/// The end of the quoted text `text` begins with, if it ends on this line.
pub(crate) fn quoted_end(text: &str) -> Option<usize> {
    let quote = text.chars().next()?;
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((at, c)) = chars.next() {
        if c == '\\' && quote == '"' {
            chars.next();
        } else if c == quote {
            // '' inside single quotes is one quote.
            if quote == '\'' && chars.peek().is_some_and(|(_, next)| *next == '\'') {
                chars.next();
            } else {
                return Some(at + 1);
            }
        }
    }

    None
}

/// The end of the `[…]` or `{…}` that `text` begins with, or of the line when it goes on below.
fn flow_end(text: &str) -> usize {
    let (mut depth, mut at) = (0_usize, 0);
    while let Some(c) = text[at..].chars().next() {
        match c {
            '"' | '\'' => match quoted_end(&text[at..]) {
                Some(end) => {
                    at += end;
                    continue;
                }
                None => return text.len(),
            },
            '[' | '{' => depth += 1,
            ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
        at += c.len_utf8();
    }

    text.len()
}

/// The text a value on one line stands for. None for an alias, an anchor or anything but text.
fn decoded(token: &str) -> Option<String> {
    match token.chars().next() {
        None => Some(String::new()),
        Some('&' | '*' | '!' | '[' | '{' | '|' | '>') => None,
        Some('"' | '\'') => serde_norway::from_str(token).ok(),
        _ => Some(token.to_owned()),
    }
}

/// As YAML's double quotes take any text on one line.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }

    out + "\""
}

fn plain_or_quoted(text: &str) -> String {
    let plain = text
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '/' | '_' | '.' | ':' | '-'))
        && serde_norway::from_str::<Value>(text).is_ok_and(|value| value == text);

    if plain { text.to_owned() } else { quoted(text) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"# My wiki
services:
  # the page itself
  web:
    image: "ghcr.io/me/wiki:1.2" # pinned
    labels:
      # shown on Home
      rizzy.name: Wiki # short
      other: 'kept'
    volumes:
      - uploads:/srv/uploads   # pictures
      - type: volume
        source: cache
        target: /var/cache
        read_only: true
    command: |
      serve
      # not a comment


  db:
    image: docker.io/library/postgres:18.1
    labels: # a list here
    - "rizzy.name=Data"
    - com.example=1
    volumes:
    - db-data:/var/lib/postgresql
    - /srv/backup:/backup:ro
    # the last word on db

  worker:
    image: ghcr.io/me/wiki:${TAG:-1.2}

volumes:
  uploads:
  # rebuilt at every start
  cache:
    driver: local
  db-data:

# the end
"#;

    /// Makes the edit on the file with both kinds of line ends, and answers what changed in it as
    /// a diff: `-` for a line that went, `+` for one that came.
    fn changed(edit: impl Fn(&str) -> Result<String, Refusal>) -> Vec<String> {
        let after = edit(FILE).unwrap();
        let windows = edit(&FILE.replace('\n', "\r\n")).unwrap();
        assert_eq!(windows, after.replace('\n', "\r\n"));
        // Nor does it matter whether the last line has an end.
        assert_eq!(edit(FILE.trim_end()).unwrap(), after.trim_end());

        let (old, new): (Vec<&str>, Vec<&str>) = (FILE.lines().collect(), after.lines().collect());
        let mut diff = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < old.len() || j < new.len() {
            if i < old.len() && j < new.len() && old[i] == new[j] {
                (i, j) = (i + 1, j + 1);
                continue;
            }
            let came = new[j.min(new.len())..].iter().position(|line| old.get(i) == Some(line));
            let went = old[i.min(old.len())..].iter().position(|line| new.get(j) == Some(line));
            match (went, came) {
                (Some(went), came) if came.is_none_or(|came| went < came) => {
                    diff.extend(old[i..i + went].iter().map(|line| format!("-{line}")));
                    i += went;
                }
                (_, Some(came)) => {
                    diff.extend(new[j..j + came].iter().map(|line| format!("+{line}")));
                    j += came;
                }
                _ => {
                    diff.extend(old.get(i).map(|line| format!("-{line}")));
                    diff.extend(new.get(j).map(|line| format!("+{line}")));
                    (i, j) = (i + 1, j + 1);
                }
            }
        }

        diff
    }

    #[test]
    fn a_label_is_set_in_the_style_the_labels_have() {
        assert_eq!(
            changed(|file| set_label(file, "web", "rizzy.name", Some("The \"big\" $ wiki"))),
            [
                "-      rizzy.name: Wiki # short",
                r#"+      rizzy.name: "The \"big\" $$ wiki" # short"#
            ]
        );
        assert_eq!(
            changed(|file| set_label(file, "web", "rizzy.icon", Some("brand:wikijs"))),
            [r#"+      rizzy.icon: "brand:wikijs""#]
        );
        assert_eq!(
            changed(|file| set_label(file, "db", "rizzy.name", Some("Main data"))),
            [r#"-    - "rizzy.name=Data""#, r#"+    - "rizzy.name=Main data""#]
        );
        assert_eq!(
            changed(|file| set_label(file, "db", "rizzy.update", Some("patch"))),
            [r#"+    - "rizzy.update=patch""#]
        );
        assert_eq!(
            changed(|file| set_label(file, "worker", "rizzy.update", Some("true"))),
            ["+    labels:", r#"+      rizzy.update: "true""#]
        );
        assert_eq!(set_label(FILE, "web", "rizzy.name", Some("Wiki")).unwrap(), FILE);
    }

    #[test]
    fn a_label_goes_and_takes_an_empty_block_along() {
        assert_eq!(
            changed(|file| set_label(file, "web", "rizzy.name", None)),
            ["-      rizzy.name: Wiki # short"]
        );
        assert_eq!(
            changed(|file| set_label(file, "db", "rizzy.name", None)),
            [r#"-    - "rizzy.name=Data""#]
        );
        assert_eq!(set_label(FILE, "worker", "rizzy.name", None).unwrap(), FILE);

        let named = set_label(FILE, "worker", "rizzy.name", Some("Jobs")).unwrap();
        assert_eq!(set_label(&named, "worker", "rizzy.name", None).unwrap(), FILE);
        let folded = "services:\n  a:\n    labels:\n      rizzy.name: >-\n        One\n        two\n    image: x\n";
        assert_eq!(
            set_label(folded, "a", "rizzy.name", None).unwrap(),
            "services:\n  a:\n    image: x\n"
        );
    }

    #[test]
    fn a_version_changes_and_the_rest_of_its_line_stays() {
        assert_eq!(
            changed(|file| set_version(file, "web", "1.3.0")),
            [
                r#"-    image: "ghcr.io/me/wiki:1.2" # pinned"#,
                r#"+    image: "ghcr.io/me/wiki:1.3.0" # pinned"#
            ]
        );
        let version = |image: &str| {
            set_version(&format!("services:\n  a:\n    image: {image}\n"), "a", "2").map(|text| {
                text.trim_end()
                    .rsplit_once("image: ")
                    .expect("still there")
                    .1
                    .to_owned()
            })
        };
        assert_eq!(version("nginx").unwrap(), "nginx:2");
        assert_eq!(version("home.lan:5000/nginx").unwrap(), "home.lan:5000/nginx:2");
        assert_eq!(version("${REGISTRY:-a.b}/nginx:1").unwrap(), "${REGISTRY:-a.b}/nginx:2");
        for (image, variable) in [
            ("${IMAGE}", "IMAGE"),
            ("x:${TAG}", "TAG"),
            ("x:${TAG:-1}", "TAG"),
            ("x:$V", "V"),
        ] {
            assert_eq!(
                version(image).unwrap_err(),
                format!("The version comes from the variable {variable}.")
            );
        }
        assert_eq!(
            version(&format!("nginx:1@sha256:{}", "a".repeat(64))).unwrap_err(),
            PINNED
        );
        assert_eq!(
            version("*image").unwrap_err(),
            "The file can't be read: unknown anchor at line 3 column 12"
        );
        assert!(set_version(FILE, "web", "1 2").is_err());
        assert_eq!(
            set_version("services:\n  a:\n    build: .\n    image: x:1\n", "a", "2").unwrap_err(),
            BUILT
        );
    }

    #[test]
    fn a_block_is_taken_out_and_put_back() {
        let web = block(FILE, "web").unwrap();
        assert!(web.starts_with("web:\n  image: \"ghcr.io/me/wiki:1.2\" # pinned\n  labels:\n    # shown on Home\n"));
        assert!(web.ends_with("  command: |\n    serve\n    # not a comment\n"));
        assert!(block(FILE, "db").unwrap().ends_with("  # the last word on db\n"));
        for service in ["web", "db", "worker"] {
            let same = block(FILE, service).unwrap();
            assert_eq!(replace_block(FILE, service, &same).unwrap(), FILE);
            assert_eq!(replace_block(FILE, service, same.trim_end()).unwrap(), FILE);
        }

        assert_eq!(
            changed(|file| {
                let new = web.replace("    serve\n", "    serve --fast\n\n") + "  restart: always\n";
                replace_block(file, "web", &new)
            }),
            ["-      serve", "+      serve --fast", "+", "+    restart: always"]
        );
    }

    #[test]
    fn a_block_stays_one_service() {
        for (new, reason) in [
            ("image: x\n", "Keep `web:` as the first line"),
            ("site:\n  image: x\n", "Keep `web:` as the first line"),
            ("", "Keep `web:` as the first line"),
            ("web:\n  image: x\nevil:\n  image: y\n", "Indent everything below"),
            ("web:\n  image: [\n", "The file couldn't be read any more"),
        ] {
            let refusal = replace_block(FILE, "web", new).unwrap_err();
            assert!(refusal.starts_with(reason), "{new:?}: {refusal}");
        }
    }

    #[test]
    fn a_volume_is_attached_and_declared_once() {
        assert_eq!(
            changed(|file| attach_volume(file, "web", "db-data", "/data/", true)),
            ["+      - db-data:/data:ro"]
        );
        assert_eq!(
            changed(|file| attach_volume(file, "db", "wal", "/wal", false)),
            ["+    - wal:/wal", "+  wal:"]
        );
        assert_eq!(
            changed(|file| attach_volume(file, "worker", "7", "/my data", false)),
            ["+    volumes:", r#"+      - "7:/my data""#, r#"+  "7":"#]
        );
        assert_eq!(
            attach_volume("services:\n    a:\n        image: x", "a", "data", "/data", false).unwrap(),
            "services:\n    a:\n        image: x\n        volumes:\n            - data:/data\nvolumes:\n    data:"
        );
    }

    #[test]
    fn a_volume_that_does_not_fit_is_refused() {
        for (volume, target, reason) in [
            ("a b", "/x", "`a b` can't be the name of a volume"),
            ("../x", "/x", "`../x` can't be the name of a volume"),
            ("a", "x", "Give the whole path"),
            ("a", "/", "Give the whole path"),
            ("a", "/x/../y", "Give the whole path"),
            ("a", "/x:ro", "Give the whole path"),
            ("a", "/srv/uploads/", "web already has `uploads` at /srv/uploads."),
            ("a", "/var/cache", "web already has `cache` at /var/cache."),
        ] {
            let refusal = attach_volume(FILE, "web", volume, target, false).unwrap_err();
            assert!(refusal.starts_with(reason), "{refusal}");
        }
        let inline = "services:\n  a:\n    image: x\nvolumes: {b: {}}\n";
        assert_eq!(attach_volume(inline, "a", "c", "/c", false).unwrap_err(), TOP_VOLUMES);
        // Nothing has to be written there for one that is declared.
        assert!(attach_volume(inline, "a", "b", "/b", false).is_ok());
    }

    #[test]
    fn a_volume_is_detached_and_its_declaration_with_the_last_use() {
        assert_eq!(
            changed(|file| detach_volume(file, "web", "/srv/uploads")),
            ["-      - uploads:/srv/uploads   # pictures", "-  uploads:"]
        );
        assert_eq!(
            changed(|file| detach_volume(file, "web", "/var/cache")),
            [
                "-      - type: volume",
                "-        source: cache",
                "-        target: /var/cache",
                "-        read_only: true",
                "-  cache:",
                "-    driver: local"
            ]
        );

        let shared = attach_volume(FILE, "worker", "uploads", "/in", false).unwrap();
        let left = detach_volume(&shared, "web", "/srv/uploads").unwrap();
        assert!(left.contains("\n  uploads:\n"));
        assert_eq!(detach_volume(&shared, "worker", "/in").unwrap(), FILE);

        let only = "services:\n  a:\n    image: x\n    volumes:\n      - b:/b\nvolumes:\n  b:\n";
        assert_eq!(
            detach_volume(only, "a", "/b").unwrap(),
            "services:\n  a:\n    image: x\n"
        );
    }

    #[test]
    fn only_a_named_volume_of_the_file_is_detached() {
        assert!(
            detach_volume(FILE, "db", "/backup")
                .unwrap_err()
                .contains("not a named volume")
        );
        assert!(
            detach_volume(FILE, "db", "/nowhere")
                .unwrap_err()
                .contains("no volume of db")
        );
        let external = "services:\n  a:\n    image: x\n    volumes:\n      - b:/b\nvolumes:\n  b: {external: true}\n";
        assert!(
            detach_volume(external, "a", "/b")
                .unwrap_err()
                .contains("outside this file")
        );
    }

    #[test]
    fn what_cannot_be_changed_safely_is_refused_in_words() {
        let refusal = |text: &str| {
            let refusals = [
                set_label(text, "web", "rizzy.name", Some("New")).unwrap_err(),
                attach_volume(text, "web", "new", "/new", false).unwrap_err(),
            ];
            assert!(
                refusals
                    .iter()
                    .all(|refusal| refusal.ends_with('.') || refusal.contains("can't be read"))
            );
            refusals
        };

        let [tabs, _] = refusal("services:\n\tweb:\n\t\timage: x\n");
        assert_eq!(tabs, "The file is indented with tabs. YAML takes only spaces there.");
        let [inline, _] = refusal("services:\n  web: {image: x}\n");
        assert_eq!(inline, "web is written on one line. Edit it in the full text.");
        refusal("services: {web: {image: x}}\n");
        let [labels, volumes] = refusal("services:\n  web:\n    image: x\n    labels: {a: b}\n    volumes: ['a:/a']\n");
        assert!(labels.contains("written on one line") && volumes.contains("written on one line"));
        let [labels, volumes] = refusal(
            "x-a: &a {a: b}\nx-v: &v ['a:/a']\nservices:\n  web:\n    image: x\n    labels: *a\n    volumes: *v\n",
        );
        assert!(labels.contains("anchor") && volumes.contains("anchor"));
        refusal("x-a: &a {image: x}\nservices:\n  web:\n    <<: *a\n");
        refusal("x-a: &a {image: x}\nservices:\n  web: *a\n");
        // A change that reaches a second service through an anchor.
        let [labels, volumes] = refusal("services:\n  web: &web\n    image: x\n  copy: *web\n");
        assert!(labels.contains("another part of the file") && volumes.contains("another part of the file"));

        for service in ["nope", ""] {
            assert!(block(FILE, service).unwrap_err().contains("has no service"));
        }
        assert!(set_label("services: [", "web", "a", None).is_err());
        let merged = "x-l: &l {a: b}\nservices:\n  web:\n    image: x\n    labels:\n      <<: *l\n";
        assert!(set_label(merged, "web", "a", Some("c")).unwrap_err().contains("anchor"));
        let twice = "services:\n  web:\n    image: x\n    labels:\n      - a=1\n      - a=2\n";
        assert!(set_label(twice, "web", "a", Some("c")).unwrap_err().contains("twice"));
    }

    #[test]
    fn text_that_looks_like_yaml_is_left_alone() {
        let script = "services:\n  web:\n    image: x\n    environment:\n      labels: |\n        labels:\n          a: b\n    entrypoint:\n      - sh\n      - |\n        volumes:\n          - a:/a\n";
        assert_eq!(
            set_label(script, "web", "a", Some("c")).unwrap(),
            format!("{script}    labels:\n      a: \"c\"\n")
        );
        assert_eq!(
            attach_volume(script, "web", "b", "/a", false).unwrap(),
            format!("{script}    volumes:\n      - b:/a\nvolumes:\n  b:\n")
        );
    }

    #[test]
    fn the_blocks_tell_what_the_cards_show() {
        let env = BTreeMap::from([("PORT".to_owned(), "3000".to_owned())]);
        let [web, db, worker] = blocks(FILE, &env).try_into().expect("three services");

        assert_eq!(web.image.as_deref(), Some("ghcr.io/me/wiki:1.2"));
        assert_eq!(web.version.as_deref(), Some("1.2"));
        assert_eq!(web.display.name.as_deref(), Some("Wiki"));
        assert_eq!(
            (web.icon, web.engine, web.version_reason, web.reason),
            (None, None, None, None)
        );
        assert_eq!(
            serde_json::to_value(&web.volumes).unwrap(),
            serde_json::json!([
                { "kind": "named", "name": "uploads", "external": null, "target": "/srv/uploads", "read_only": false, "reason": null },
                { "kind": "named", "name": "cache", "external": null, "target": "/var/cache", "read_only": true, "reason": null },
            ])
        );
        assert_eq!(web.text, block(FILE, "web").unwrap());
        assert_eq!((db.engine, db.version.as_deref()), (Some("postgres"), Some("18.1")));
        assert_eq!(db.volumes[1].kind, VolumeKind::Bind);
        assert!(db.volumes[1].read_only);
        assert_eq!(worker.version.as_deref(), Some("1.2"));
        assert_eq!(
            worker.version_reason.as_deref(),
            Some("The version comes from the variable TAG.")
        );

        let odd = r#"
services:
  app: {image: "${IMAGE:?none}", ports: [80, "${PORT}", "8443:443", {target: 9}], volumes: [/data, "ext:/e", "${DIR:-/srv}:/s"]}
  built:
    build: .
    labels: ["rizzy.update=patch", "rizzy.icon=cart"]
volumes:
  ext: {external: true, name: shared}
"#;
        let [app, built] = blocks(odd, &env).try_into().expect("two services");
        assert_eq!(app.image.as_deref(), Some("${IMAGE:?none}"));
        assert_eq!(app.ports, ["80:80", "3000:3000", "8443:443", "9"]);
        // What is no port may be a password.
        let env = BTreeMap::from([("SECRET".to_owned(), "5ecret".to_owned())]);
        let wrong = "services: {app: {image: x, ports: ['${SECRET}:80', {target: '${SECRET}'}]}}";
        assert_eq!(blocks(wrong, &env)[0].ports, ["${SECRET}:80"]);
        assert_eq!(app.text, "");
        assert_eq!(
            app.reason.as_deref(),
            Some("app is written on one line. Edit it in the full text.")
        );
        assert!(app.update_reason.unwrap().contains("unnamed volume at /data"));
        let volumes: Vec<_> = app.volumes.iter().map(|v| (v.kind, v.name.as_str())).collect();
        assert_eq!(volumes, [(VolumeKind::External, "ext"), (VolumeKind::Bind, "/srv")]);
        assert_eq!(app.volumes[0].external.as_deref(), Some("shared"));
        assert!(built.built && built.update == labels::Update::Patch);
        assert_eq!(built.icon.as_deref(), Some("cart"));
        assert_eq!(built.version_reason.as_deref(), Some(BUILT));
        assert!(blocks("services: [", &env).is_empty() && blocks("", &env).is_empty());
    }
    /// What the cards of a file say about its health checks, by service.
    fn checks(file: &str) -> Vec<(String, BlockCheck)> {
        let env = BTreeMap::from([("KIND".to_owned(), "NONE".to_owned())]);

        blocks(file, &env)
            .into_iter()
            .map(|block| (block.service, block.check))
            .collect()
    }

    #[test]
    fn a_card_says_whether_there_is_a_health_check() {
        use BlockCheck::*;

        let file = r#"
services:
  tested: {image: x, healthcheck: {test: [CMD, "true"], interval: 5s}}
  refused: {image: x, healthcheck: {test: [CURL, x]}}
  off: {image: x, healthcheck: {disable: true}}
  by_variable: {image: x, healthcheck: {test: ["${KIND}"]}}
  none: {image: x, healthcheck: {test: [NONE]}}
  tuned: {image: x, healthcheck: {interval: 5s}}
  silent: {image: x}
  job: {image: x, restart: "no", healthcheck: {disable: true}}
"#;
        let expected = [
            ("tested", InFile),
            ("refused", InFile),
            ("off", Off),
            ("by_variable", Off),
            ("none", Off),
            ("tuned", NoTest),
            ("silent", Missing),
            ("job", NotNeeded),
        ]
        .map(|(service, check)| (service.to_owned(), check));
        assert_eq!(checks(file), expected);
        // A draft that can't be deployed says the same.
        let draft = file.replace("silent: {image: x}", "silent: {volumes: 3}");
        assert!(Stack::parse("s", &draft, &BTreeMap::new()).is_err());
        assert_eq!(checks(&draft), expected);
        assert_eq!(serde_json::to_value(NoTest).unwrap(), "no_test");
    }

    #[test]
    fn only_a_job_needs_no_check() {
        use BlockCheck::*;

        let file = r#"
services:
  web:
    image: x
    depends_on:
      migrate: {condition: service_completed_successfully}
      seed: {condition: service_started}
  migrate: {image: x, restart: on-failure}
  seed: {image: x, restart: "no"}
  worker: {image: x, restart: on-failure}
  api: {image: x, restart: "on-failure:3", ports: ["80:80"]}
"#;
        assert_eq!(
            checks(file),
            [
                ("web", Missing),
                ("migrate", NotNeeded),
                ("seed", NotNeeded),
                ("worker", Missing),
                ("api", Missing),
            ]
            .map(|(service, check)| (service.to_owned(), check))
        );
    }

    #[test]
    fn a_service_that_cannot_be_read_leaves_the_other_cards_alone() {
        use BlockCheck::*;

        for broken in [
            r#"ports: ["${WEB_PORT}:80"]"#,
            "restart: sometimes",
            "depends_on: [gone]",
            "depends_on: {gone: {condition: service_healthy}, migrate: {condition: service_completed_successfully}}",
        ] {
            let file = format!(
                r#"
services:
  web: {{image: x, {broken}}}
  api: {{image: x, depends_on: {{migrate: {{condition: service_completed_successfully}}, seed: {{}}}}}}
  migrate: {{image: x}}
  seed: {{image: x, restart: "no"}}
  worker: {{image: x}}
"#
            );
            assert!(Stack::parse("s", &file, &BTreeMap::new()).is_err(), "{broken}");
            assert_eq!(
                checks(&file),
                [
                    ("web", Missing),
                    ("api", Missing),
                    ("migrate", NotNeeded),
                    ("seed", NotNeeded),
                    ("worker", Missing),
                ]
                .map(|(service, check)| (service.to_owned(), check)),
                "{broken}"
            );
        }
    }

    #[test]
    fn an_example_check_fits_the_end_of_its_block() {
        let narrow = r#"
services:
  web:
    image: x
    ports: ["53:53/udp", "127.0.0.1:8443:443", "81:80"]
  plain:
    image: x
    command: |
      serve
  tuned:
    image: x
    healthcheck:
      interval: 5s
  off:
    image: x
    healthcheck: {disable: true}
  tested:
    image: x
    healthcheck: {test: x}
  job: {image: x, restart: "no"}
  inline: {image: x}
  db:
    image: postgres:18.1
"#;
        let wide: String = narrow
            .lines()
            .map(|line| format!("{}{line}\n", pad(indent(line))))
            .collect();
        for file in [narrow, &wide] {
            let all = blocks(file, &BTreeMap::new());
            let example = |name: &str| {
                all.iter()
                    .find(|block| block.service == name)
                    .unwrap()
                    .check_example
                    .clone()
            };
            let port = |name: &str| {
                let example = example(name).unwrap();
                let from = example.find("127.0.0.1:").unwrap() + "127.0.0.1:".len();
                example[from..].split('/').next().unwrap().to_owned()
            };
            assert_eq!(port("web"), "443");
            assert_eq!(port("plain"), "8080");
            for name in ["tested", "job", "inline", "db"] {
                assert_eq!(example(name), None, "{name}");
            }

            for (name, old) in [("web", None), ("plain", None), ("tuned", Some(2)), ("off", Some(1))] {
                let text = &all.iter().find(|block| block.service == name).unwrap().text;
                let with = |text: &str| replace_block(file, name, &format!("{text}{}\n", example(name).unwrap()));
                let after = match old {
                    None => with(text),
                    Some(lines) => {
                        // A second `healthcheck:` is a key twice.
                        assert!(with(text).is_err(), "{name}");
                        let kept: Vec<&str> = text.lines().collect();
                        with(&(kept[..kept.len() - lines].join("\n") + "\n"))
                    }
                };
                let stack = Stack::parse("s", &after.unwrap(), &BTreeMap::new()).unwrap();
                let service = stack.services.iter().find(|service| service.name == name).unwrap();
                assert!(matches!(service.health, Some(Health::Check(_))), "{name}");
            }
        }
    }

    #[test]
    fn a_block_grows_at_the_end_of_a_file_without_a_last_line_break() {
        for end in ["ports:\n      - \"8090:80\"", "command: |\n      serve"] {
            for line_end in ["\n", "\r\n"] {
                let file = format!("services:\n  web:\n    image: x\n    {end}").replace('\n', line_end);
                let web = blocks(&file, &BTreeMap::new()).remove(0);
                let example = web.check_example.unwrap();
                let after = replace_block(&file, "web", &format!("{}{example}\n", web.text)).unwrap();

                let added: String = example.lines().map(|line| format!("{line_end}  {line}")).collect();
                assert_eq!(after, file + &added);
                let web = blocks(&after, &BTreeMap::new()).remove(0);
                assert_eq!(web.check, BlockCheck::InFile);
            }
        }
    }
}
