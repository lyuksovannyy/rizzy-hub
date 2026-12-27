use std::collections::BTreeMap;

use hub_ops::compose_database::{Refusal, add_database};
use hub_ops::compose_edit::{self, ComposeBlock};
use hub_ops::compose_ports::fill_ports;
use hub_ops::labels::{ICON_LABEL, NAME_LABEL, UPDATE_LABEL, Update, displays_in};
use hub_ops::{Engine, Stack, VolumeKind};
use laravel::prelude::*;
use laravel::validation::Sometimes;
use serde_json::{Value, json};

use crate::http::handlers::services::NOTHING_TO_BUILD_FROM;
use crate::models::{Service, parse_env};
use crate::support::databases::{self, Links};
use crate::support::displays::Displays;
use crate::support::{authentik, env_edits, icons, proxy_ports, registry};

#[laravel::input]
#[validate(authenticated)]
pub struct ComposeEdit {
    #[validate(
        required,
        one_of("none", "details", "block", "attach_volume", "detach_volume", "database")
    )]
    pub change: String,
    /// The editors' current texts, saved or not. Left out, the saved ones.
    #[validate(max_length(200000))]
    pub compose: Sometimes<Option<String>>,
    #[validate(max_length(65535))]
    pub env: Sometimes<Option<String>>,
    /// The Compose service to change.
    #[validate(max_length(128))]
    pub service: Option<String>,

    /// For `details`: what is left out stays, and what is sent empty goes.
    #[validate(max_length(60))]
    pub display_name: Sometimes<Option<String>>,
    #[validate(max_length(2000))]
    pub icon: Sometimes<Option<String>>,
    /// Also of a new database, where empty means the newest.
    #[validate(max_length(64))]
    pub version: Option<String>,
    #[validate(one_of("off", "same_tag", "patch"))]
    pub update: Option<String>,

    /// For `block`.
    #[validate(max_length(200000))]
    pub block: Option<String>,

    #[validate(max_length(128))]
    pub volume: Option<String>,
    #[validate(max_length(500))]
    pub target: Option<String>,
    #[serde(default)]
    pub read_only: bool,

    /// For `database`.
    #[validate(max_length(20))]
    pub engine: Option<String>,
    /// The Compose service that gets the database's address.
    #[validate(max_length(128))]
    pub app: Option<String>,
}

/// The two texts of a service, saved or not.
struct Texts {
    compose: String,
    env: String,
}

struct Edited {
    texts: Texts,
    note: Option<String>,
}

/// The Compose file with one thing changed, for the editor to show before the user saves, and the
/// cards of its services. Nothing is stored here.
pub async fn store(service: Service, Valid(form): Valid<ComposeEdit>) -> laravel::Result<Json<Value>> {
    let page = Page {
        links: databases::links(&service).await?,
        service: &service,
    };
    let before = Texts {
        compose: match &form.compose {
            Sometimes::Present(text) => text.clone().unwrap_or_default(),
            Sometimes::Missing => service.compose.clone(),
        },
        env: match &form.env {
            Sometimes::Present(text) => text.clone().unwrap_or_default(),
            Sometimes::Missing => {
                authentik::hide_secrets(service.env.as_deref().map(String::as_str).unwrap_or_default())
            }
        },
    };
    let problem_before = page.problem(&before);
    if form.change == "none" {
        return page.answer(&before, problem_before, None).await;
    }

    let edited = edit(&form, &before, &page.blocks(&before)).await;
    let Edited { texts: mut after, note } = match edited {
        Ok(edited) => edited,
        Err(refusal) => return page.answer(&before, Some(refusal), None).await,
    };
    if service.source().is_none() {
        after.compose = fill_ports(&after.compose);
    }
    // A file that was wrong before may stay so: changing it is how it gets better...
    if let (None, Some(problem)) = (problem_before, page.problem(&after)) {
        return page.answer(&before, Some(problem), None).await;
    }

    page.answer(&after, None, note).await
}

/// The cards of a service's saved Compose file, with icons a page can draw.
pub async fn cards(service: &Service, links: &Links) -> Vec<ComposeBlock> {
    let env = links.with(service.variables());
    let blocks = compose_edit::blocks(&service.compose, &env);
    let displays = Displays::drafted(service, links, &service.compose, &env).await;

    with_icons(service, &displays, blocks)
}

/// What the owner should know about a stack before it is deployed.
pub async fn warnings(service: &Service, stack: &Stack) -> laravel::Result<Vec<String>> {
    let mut warnings = stack.warnings.clone();
    warnings.extend(proxy_ports::refusals(stack, service.server_id).await?);

    Ok(warnings)
}

fn with_icons(service: &Service, displays: &Displays, mut blocks: Vec<ComposeBlock>) -> Vec<ComposeBlock> {
    for block in &mut blocks {
        if let Some(display) = displays.in_service(&service.app_name, &block.service) {
            block.display = display;
        }
    }

    blocks
}

/// The service whose texts are edited, and what its project adds to them.
struct Page<'a> {
    service: &'a Service,
    links: Links,
}

impl Page<'_> {
    fn env(&self, texts: &Texts) -> BTreeMap<String, String> {
        self.links.with(parse_env(&texts.env))
    }

    fn blocks(&self, texts: &Texts) -> Vec<ComposeBlock> {
        compose_edit::blocks(&texts.compose, &self.env(texts))
    }

    fn stack(&self, texts: &Texts) -> hub_ops::Result<Stack> {
        self.links
            .stack_from(self.service, &texts.compose, parse_env(&texts.env))
    }

    /// Why a deploy of these texts would be refused. An empty file is only not there yet.
    fn problem(&self, texts: &Texts) -> Option<String> {
        if texts.compose.trim().is_empty() {
            return None;
        }

        match self.stack(texts) {
            Err(error) => Some(error.to_string()),
            Ok(stack) if stack.builds() && self.service.source().is_none() => Some(NOTHING_TO_BUILD_FROM.to_owned()),
            Ok(_) => None,
        }
    }

    async fn answer(&self, texts: &Texts, error: Option<String>, note: Option<String>) -> laravel::Result<Json<Value>> {
        let warnings = match self.stack(texts) {
            Ok(stack) => warnings(self.service, &stack).await?,
            Err(_) if error.is_some() => Vec::new(),
            Err(_) => self.problem(texts).into_iter().collect(),
        };
        let displays = Displays::drafted(self.service, &self.links, &texts.compose, &self.env(texts)).await;

        Ok(Json(json!({
            "compose": texts.compose,
            "env": texts.env,
            "blocks": with_icons(self.service, &displays, self.blocks(texts)),
            "warnings": warnings,
            "error": error,
            "note": note,
        })))
    }
}

async fn edit(form: &ComposeEdit, texts: &Texts, blocks: &[ComposeBlock]) -> Result<Edited, Refusal> {
    let of = form.service.as_deref().unwrap_or_default();
    let target = form.target.as_deref().unwrap_or_default();
    let compose = texts.compose.as_str();

    let (compose, note) = match form.change.as_str() {
        "details" => {
            let block = find(blocks, of)?;
            let compose = details(form, compose, &texts.env, block)?;
            let version = form.version.as_deref().unwrap_or_default();
            (compose, data_note(block, version))
        }
        "block" => {
            let block = form.block.as_deref().unwrap_or_default();
            (compose_edit::replace_block(compose, of, block)?, None)
        }
        "attach_volume" => {
            let volume = form.volume.as_deref().unwrap_or_default();
            let compose = compose_edit::attach_volume(compose, of, volume, target, form.read_only)?;
            (
                compose,
                (!form.read_only).then(|| shared_note(blocks, of, volume)).flatten(),
            )
        }
        "detach_volume" => {
            // The card shows a path with its variables filled in, which the file doesn't have.
            let shown = target.trim().trim_end_matches('/');
            let volume = blocks
                .iter()
                .filter(|block| block.service == of)
                .flat_map(|block| &block.volumes)
                .find(|volume| volume.target == shown);
            if let Some(reason) = volume.and_then(|volume| volume.reason.clone()) {
                return Err(reason);
            }
            let compose = compose_edit::detach_volume(compose, of, target)?;
            let note = left_behind(blocks, &compose);
            (compose, note)
        }
        _ => return database(form, texts).await,
    };

    Ok(Edited {
        texts: Texts {
            compose,
            env: texts.env.clone(),
        },
        note,
    })
}

fn details(form: &ComposeEdit, compose: &str, env: &str, block: &ComposeBlock) -> Result<String, Refusal> {
    let of = &block.service;
    let mut text = compose.to_owned();

    if let Sometimes::Present(name) = &form.display_name {
        let name = name.as_deref().map(str::trim).filter(|name| !name.is_empty());
        if name.is_some_and(|name| name.contains(char::is_control)) {
            return Err("A name is one line of text.".into());
        }
        if name != block.display.name.as_deref() {
            text = compose_edit::set_label(&text, of, NAME_LABEL, name)?;
            if name.is_none()
                && displays_in(&text, &parse_env(env))
                    .get(of)
                    .is_some_and(|display| display.name.is_some())
            {
                return Err("The name comes from the label homepage.name. Take it out in the full text.".into());
            }
        }
    }
    if let Sometimes::Present(icon) = &form.icon {
        let icon = icon.as_deref().map(str::trim).filter(|icon| !icon.is_empty());
        if icon != block.icon.as_deref() {
            icon.map_or(Ok(()), |icon| icons::check(icon, true))?;
            text = compose_edit::set_label(&text, of, ICON_LABEL, icon)?;
        }
    }
    let update = form.update.as_deref().map(wanted);
    if let Some(update) = update.filter(|update| *update != block.update) {
        if let (true, Some(reason)) = (update != Update::Off, &block.update_reason) {
            return Err(reason.clone());
        }
        text = compose_edit::set_label(&text, of, UPDATE_LABEL, update.label())?;
    }
    if let Some(version) = form.version.as_deref().filter(|version| !version.is_empty())
        && block.version.as_deref() != Some(version)
    {
        text = compose_edit::set_version(&text, of, version)?;
    }

    Ok(text)
}

async fn database(form: &ComposeEdit, texts: &Texts) -> Result<Edited, Refusal> {
    let engine = form
        .engine
        .as_deref()
        .and_then(Engine::from_key)
        .ok_or("Pick one of the databases on offer.")?;
    let app = form.app.as_deref().filter(|app| !app.is_empty());
    let update = form.update.as_deref().map(wanted).unwrap_or_default();
    let (version, note) = match form.version.as_deref().filter(|version| !version.is_empty()) {
        Some(version) => (version.to_owned(), None),
        None => {
            let versions = registry::versions(engine).await;
            let note = versions.fallback_note();
            (versions.latest, note)
        }
    };
    let draft = add_database(&texts.compose, &parse_env(&texts.env), engine, &version, app, update)?;

    Ok(Edited {
        texts: Texts {
            compose: draft.compose,
            env: env_edits::with_variables(&texts.env, &draft.env),
        },
        note,
    })
}

fn wanted(update: &str) -> Update {
    match update {
        "same_tag" => Update::SameTag,
        "patch" => Update::Patch,
        _ => Update::Off,
    }
}

fn find<'a>(blocks: &'a [ComposeBlock], service: &str) -> Result<&'a ComposeBlock, Refusal> {
    blocks
        .iter()
        .find(|block| block.service == service)
        .ok_or_else(|| format!("The file has no service `{service}`."))
}

/// Said when `service` now writes to a volume that others write to as well.
fn shared_note(before: &[ComposeBlock], service: &str, volume: &str) -> Option<String> {
    let writes = |block: &&ComposeBlock| {
        block.service != service
            && block
                .volumes
                .iter()
                .any(|mount| mount.kind != VolumeKind::Bind && mount.name == volume && !mount.read_only)
    };
    let others: Vec<&str> = before
        .iter()
        .filter(writes)
        .map(|block| block.service.as_str())
        .collect();
    if others.is_empty() {
        return None;
    }

    Some(format!(
        "{} and {service} {} write to `{volume}` now.",
        others.join(", "),
        if others.len() == 1 { "both" } else { "all" },
    ))
}

/// Said when a database with data gets a version that keeps its data in another form.
fn data_note(block: &ComposeBlock, version: &str) -> Option<String> {
    let engine = Engine::from_key(block.engine?)?;
    let old = release_line(engine, block.version.as_deref()?)?;
    let new = release_line(engine, version)?;
    if old == new || block.volumes.is_empty() {
        return None;
    }

    let written = |line: &[u32]| line.iter().map(u32::to_string).collect::<Vec<_>>().join(".");
    let (label, is_newer) = (engine.label(), new > old);
    let (old, new) = (written(&old), written(&new));
    if is_newer && engine != Engine::Postgres {
        return Some(format!(
            "{label} {new} changes the data of {old}, and {old} can't read it afterwards. Make a backup first."
        ));
    }
    let way_out = match engine.dump_tool() {
        Some(_) => "Make a dump first and load it into a new database.".to_owned(),
        None => format!("Give it a new volume, or keep {old}."),
    };

    Some(format!("{label} {new} can't read the data of {old}. {way_out}"))
}

/// The numbers of a tag within which an engine keeps the form of its data: `[17]` of `17.2-alpine`
/// and of pgvector's `0.8.0-pg17`.
fn release_line(engine: Engine, tag: &str) -> Option<Vec<u32>> {
    let release = tag
        .split('-')
        .find_map(|part| part.strip_prefix("pg"))
        .or_else(|| tag.split('-').next())?;
    let parts = if engine == Engine::MariaDb { 2 } else { 1 };

    release.split('.').take(parts).map(|part| part.parse().ok()).collect()
}

/// Said when a volume isn't in the file any more: taking it out deletes nothing.
fn left_behind(before: &[ComposeBlock], after: &str) -> Option<String> {
    let after = compose_edit::blocks(after, &Default::default());
    let named = |blocks: &[ComposeBlock]| -> Vec<String> {
        blocks
            .iter()
            .flat_map(|block| &block.volumes)
            .filter(|volume| volume.kind == VolumeKind::Named)
            .map(|volume| volume.name.clone())
            .collect()
    };
    let left = named(&after);
    let gone = named(before).into_iter().find(|name| !left.contains(name))?;

    Some(format!("The volume `{gone}` stays on the machine with its data."))
}
