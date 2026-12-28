use std::collections::BTreeMap;

use laravel::config::Section;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use hub_ops::compose_errors::explain;
use hub_ops::git::Address;
use hub_ops::{Stack, compose_edit};

use crate::config::hub::Hub;
use crate::models::{GitProvider, Service, ServiceFile, parse_env};
use crate::support::git::{self, GitError, InForce, Origin, Reader, Snapshot, Source};
use crate::support::{container_icons, databases};

#[laravel::input]
#[validate(authenticated)]
pub struct GitSource {
    /// A connected account's UUID. Without it the repository is a public one at `git_url`.
    #[validate(max_length(36))]
    pub git_provider: Option<String>,
    /// `owner/name`, with an account.
    #[validate(max_length(201))]
    pub repository: Option<String>,
    #[validate(max_length(500))]
    pub git_url: Option<String>,
    /// Empty means the one the repository opens with.
    #[validate(max_length(200))]
    pub branch: Option<String>,
    #[validate(required, max_length(300))]
    pub compose_path: String,
}

/// Points the service at a repository. The Compose file is read now, so a wrong path or a
/// refused token shows on the form instead of in the next deploy. One the hub can't deploy is taken
/// all the same: it can only be overridden once the service is connected. Files the service overrides
/// stay, also for another repository: it may be the same one at a new address.
pub async fn update(
    hub: Section<Hub>,
    mut service: Service,
    Valid(form): Valid<GitSource>,
) -> laravel::Result<Redirect> {
    let (source, snapshot) = fetch(&hub, &form).await?;
    let in_force = match git::in_force(&service, &source, &snapshot).await {
        Ok(in_force) => in_force,
        Err(error) => invalid!(compose_path => error.to_string()),
    };
    let flaw = flaw(&in_force.compose, service.env.as_deref().map(String::as_str));
    // With services in it, the file can be put right here; without any it is the wrong file.
    if let Some(flaw) = &flaw
        && compose_edit::blocks(&in_force.compose, &BTreeMap::new()).is_empty()
    {
        invalid!(compose_path => format!("{}: {flaw}", source.path));
    }
    let path = source.path.clone();

    let overridden = in_force.overridden;
    let is_same = match service.source() {
        Some(before) => {
            before.origin == source.origin || git::is_same_repository(&before.origin, &source.origin).await?
        }
        None => false,
    };
    let is_elsewhere = service.source().is_some() && !is_same;
    let before = container_icons::wanted(&service).await?;
    connect(&mut service, source, snapshot, in_force, is_same).await?;
    look_at_others(&hub, &service).await?;
    databases::adopt_detected(&service).await?;
    container_icons::refresh_changed(&hub, &before, &service).await?;
    let webhook = match is_elsewhere {
        true => "\nIts webhook has a new secret: set it up in this repository if pushes should deploy.",
        false => "",
    };
    if let Some(flaw) = flaw {
        inertia::flash(
            "error",
            format!(
                "Connected, but {path} can't be deployed as it is. {flaw}\nChange it in the full text below and save it: your own version is used from then on.{webhook}"
            ),
        )?;
        return Ok(Redirect::back());
    }
    let message = match overridden {
        true => "Connected. Your own version of its Compose file is used. Deploy to apply it.",
        false => "Connected. Deploy to apply it.",
    };
    inertia::flash("toast", format!("{message}{webhook}"))?;

    Ok(Redirect::back())
}

/// Back to a Compose file edited by hand, starting from the one in force.
pub async fn destroy(mut service: Service) -> laravel::Result<Redirect> {
    update!(service {
        git_provider_id: None,
        repository: None,
        git_url: None,
        branch: None,
        compose_path: None,
        commit: None,
        repository_compose: None,
        webhook_secret: None,
    })
    .await?;
    ServiceFile::query()
        .filter(ServiceFile::service_id.eq(service.id))
        .delete()
        .await?;
    inertia::flash("toast", "Disconnected from Git. The Compose file is yours to edit.")?;

    Ok(Redirect::back())
}

/// The checked source and its Compose file, or the form error that explains why not.
async fn fetch(hub: &Hub, form: &GitSource) -> laravel::Result<(Source, Snapshot)> {
    let origin = match origin(
        form.git_provider.as_deref(),
        form.repository.as_deref(),
        form.git_url.as_deref(),
    )
    .await?
    {
        Ok(origin) => origin,
        Err(("git_provider", message)) => invalid!(git_provider => message),
        Err(("git_url", message)) => invalid!(git_url => message),
        Err((_, message)) => invalid!(repository => message),
    };

    match read(hub, origin.clone(), form).await {
        Ok(found) => Ok(found),
        Err(GitError::Branch(message)) => invalid!(branch => message),
        Err(GitError::File(message)) => invalid!(compose_path => message),
        Err(error) => match origin {
            Origin::Account { .. } => invalid!(repository => error.to_string()),
            Origin::Url(_) => invalid!(git_url => error.to_string()),
        },
    }
}

async fn read(hub: &Hub, origin: Origin, form: &GitSource) -> Result<(Source, Snapshot), GitError> {
    let reader = Reader::new(hub, &origin).await?;
    let branch = match form
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|branch| !branch.is_empty())
    {
        Some(branch) => branch.to_owned(),
        None => reader
            .branches()
            .await?
            .default
            .ok_or_else(|| GitError::Branch("The repository is empty: it has no branch yet.".into()))?,
    };
    let source = Source::new(origin, &branch, &form.compose_path)?;
    let snapshot = reader.snapshot(&source).await?;

    Ok((source, snapshot))
}

/// Why the deploy would refuse a Compose file.
fn flaw(compose: &str, env: Option<&str>) -> Option<String> {
    Stack::parse("check", compose, &parse_env(env.unwrap_or_default()))
        .err()
        .map(|error| explain(&error, compose))
}

async fn connect(
    service: &mut Service,
    source: Source,
    snapshot: Snapshot,
    in_force: InForce,
    is_same: bool,
) -> laravel::Result<()> {
    // Another repository gets a secret of its own, or pushes to the one before would deploy this one.
    let secret = match service.webhook_secret.take().filter(|_| is_same) {
        Some(secret) => String::clone(&secret),
        None => hub_ops::hex(24),
    };
    let (git_provider_id, repository, git_url) = match source.origin {
        Origin::Account {
            provider_id,
            repository,
        } => (provider_id, Some(repository), None),
        Origin::Url(url) => (None, None, Some(url)),
    };

    update!(service {
        git_provider_id,
        repository,
        git_url,
        branch: Some(source.branch),
        compose_path: Some(source.path),
        commit: Some(snapshot.commit),
        compose: in_force.compose,
        repository_compose: snapshot.compose,
        webhook_secret: Some(secret),
    })
    .await
}

/// Notes which of the other files the service overrides are different ones here. What can't be read
/// is looked at again by the next build.
async fn look_at_others(hub: &Hub, service: &Service) -> laravel::Result<()> {
    let (Some(source), Some(commit)) = (service.source(), service.commit.as_deref()) else {
        return Ok(());
    };
    let mut others = git::overrides(service).await?;
    others.retain(|file| file.path != source.path);
    if others.is_empty() {
        return Ok(());
    }

    let Ok(reader) = Reader::of(hub, service).await else {
        return Ok(());
    };
    let Ok(checkout) = reader.at(&source, commit).await else {
        return Ok(());
    };
    for mut file in others {
        if let Ok(original) = checkout.file(&file.path).await {
            git::note_original(&mut file, original.as_deref()).await?;
        }
    }

    Ok(())
}

/// The repository a form or a query names, or the field that is wrong and why.
pub async fn origin(
    provider: Option<&str>,
    repository: Option<&str>,
    url: Option<&str>,
) -> laravel::Result<Result<Origin, (&'static str, &'static str)>> {
    let given = |value: Option<&'_ str>| {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };

    Ok(match (given(provider), given(url)) {
        (Some(_), Some(_)) => Err(("git_url", "Pick an account or give an address, not both.")),
        (None, Some(url)) => match Address::parse(&url) {
            Ok(address) => Ok(Origin::Url(address.as_str().to_owned())),
            Err(message) => Err(("git_url", message)),
        },
        (None, None) => Err(("git_url", "Type the address, like https://github.com/me/blog.")),
        (Some(provider), None) => {
            let name = git::repository_name(&given(repository).unwrap_or_default());
            match (GitProvider::by_uuid(&provider).await?, name) {
                (None, _) => Err(("git_provider", "Pick a connected Git account.")),
                (_, Err(message)) => Err(("repository", message)),
                (Some(provider), Ok(repository)) => Ok(Origin::Account {
                    provider_id: Some(provider.id),
                    repository,
                }),
            }
        }
    })
}
