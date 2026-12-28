use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::{Sometimes, invalid};
use serde::Deserialize;
use serde_json::{Value, json};

use hub_ops::Stack;

use crate::config::hub::Hub;
use crate::models::{Service, ServiceFile};
use crate::support::git::{self, Checkout, GitError, MAX_TEXT, Opened, Reader, Source};
use crate::support::{container_icons, databases};

/// Files one service may override besides its Compose file, which the service's own form saves too.
const MAX_FILES: usize = 50;

#[laravel::input]
#[validate(authenticated)]
pub struct FileText {
    /// Empty is a file with nothing in it.
    #[validate(max_length(200000))]
    pub content: Sometimes<Option<String>>,
    /// The `version` that `show` answered with. Without it nobody is taken to have looked.
    #[validate(max_length(64))]
    pub opened: Option<String>,
}

/// The `version` of a file the repository doesn't have.
const NO_FILE: &str = "none";

#[derive(Deserialize)]
pub struct FilePath {
    path: String,
}

/// Every file of the repository at the commit last fetched, and the ones the service has of its
/// own. A failure is an answer too, beside the service's own.
pub async fn index(hub: Section<Hub>, service: Service) -> laravel::Result<Json<Value>> {
    let source = service.source().or_abort(404)?;
    let own = git::overrides(&service).await?;
    let builds = match databases::links(&service).await?.stack(&service) {
        Ok(stack) => stack.builds(),
        Err(_) => true,
    };

    let read = async {
        let reader = Reader::of(&hub, &service).await?;
        let checkout = checkout(&reader, &service, &source).await?;
        let files = checkout.files().await?;
        let mut outdated = Vec::new();
        for file in &own {
            let original = original(&service, &source, &checkout, &file.path).await;
            // One too large to read is another by now than the one it was made from...
            if original.map_or(true, |text| file.is_outdated(text.as_deref().map(str::as_bytes))) {
                outdated.push(file.path.clone());
            }
        }
        Ok::<_, GitError>((files, outdated, checkout.commit))
    }
    .await;
    let (files, outdated, commit, error) = match read {
        Ok((files, outdated, commit)) => (files, outdated, Some(commit), None),
        Err(error) => (Vec::new(), Vec::new(), service.commit.clone(), Some(error.to_string())),
    };

    let is_own = |path: &str| own.iter().any(|file| file.path == path);
    let row = |path: &str, added: bool| {
        json!({
            "path": path,
            "overridden": is_own(path),
            "changed": outdated.iter().any(|outdated| outdated == path),
            "added": added,
            "editable": git::file_path(path).is_ok(),
        })
    };
    let added = own.iter().filter(|file| error.is_none() && !files.contains(&file.path));
    let unread = own.iter().filter(|_| error.is_some());
    let rows: Vec<Value> = files
        .iter()
        .map(|path| row(path, false))
        .chain(added.map(|file| row(&file.path, true)))
        .chain(unread.map(|file| row(&file.path, false)))
        .collect();

    Ok(Json(
        json!({ "files": rows, "commit": commit, "builds": builds, "error": error }),
    ))
}

/// One file as the service uses it and as the repository has it.
pub async fn show(
    hub: Section<Hub>,
    service: Service,
    Params(asked): Params<FilePath>,
) -> laravel::Result<Json<Value>> {
    let source = service.source().or_abort(404)?;
    let path = git::file_path(&asked.path).ok().or_abort(404)?;
    let own = own(&service, &path).await?;

    let read = async {
        let reader = Reader::of(&hub, &service).await?;
        let checkout = checkout(&reader, &service, &source).await?;
        original(&service, &source, &checkout, &path).await
    }
    .await;
    let (repository, version, error) = match read {
        Ok(text) => {
            let version = text
                .as_deref()
                .map_or(NO_FILE.to_owned(), |text| git::version(text.as_bytes()));
            (text, Some(version), None)
        }
        Err(error) => (None, None, Some(error.to_string())),
    };

    Ok(Json(json!({
        "path": path,
        "content": own.as_ref().map(|file| file.content.as_str()).or(repository.as_deref()),
        "repository": repository,
        "version": version,
        "overridden": own.is_some(),
        "changed": error.is_none()
            && own.is_some_and(|file| file.is_outdated(repository.as_deref().map(str::as_bytes))),
        "error": error,
    })))
}

pub async fn update(
    hub: Section<Hub>,
    mut service: Service,
    Params(asked): Params<FilePath>,
    Valid(form): Valid<FileText>,
) -> laravel::Result<Redirect> {
    let source = service.source().or_abort(404)?;
    let path = match git::file_path(&asked.path) {
        Ok(path) => path,
        Err(message) => invalid!(path => message),
    };
    let Some(content) = form.content.present() else {
        invalid!(content => "Not saved. No text was sent.");
    };
    let content = content.as_deref().unwrap_or_default();
    if content.len() > MAX_TEXT {
        invalid!(content => "The file is larger than 200 KB.");
    }
    let opened = match form.opened.as_deref() {
        Some(NO_FILE) => Opened::Version(None),
        Some(hash) => Opened::Version(Some(hash.to_owned())),
        None => Opened::Nothing,
    };
    let earlier = git::overrides(&service).await?;
    let is_new = !earlier.iter().any(|file| file.path == path);
    let others = earlier.iter().filter(|file| file.path != source.path).count();
    if is_new && path != source.path && others >= MAX_FILES {
        invalid!(content => "This service overrides 50 files already, besides its Compose file. Go back to the repository's version of one first.");
    }

    let overridden = if path == source.path {
        if let Err(error) = Stack::parse("check", content, &service.variables()) {
            invalid!(content => error.to_string());
        }
        let before = container_icons::wanted(&service).await?;
        let overridden = git::save_compose(&mut service, content, opened).await?;
        databases::adopt_detected(&service).await?;
        container_icons::refresh_changed(&hub, &before, &service).await?;
        overridden
    } else {
        let read = async {
            let reader = Reader::of(&hub, &service).await?;
            let checkout = checkout(&reader, &service, &source).await?;
            if is_new && let Some(obstacle) = git::obstacle(&path, &checkout.entries().await?, &earlier) {
                return Ok(Err(obstacle));
            }
            checkout.file(&path).await.map(Ok)
        }
        .await;
        match read {
            Ok(Ok(original)) => git::save_file(&service, &path, content, original.as_deref(), opened).await?,
            Ok(Err(obstacle)) => invalid!(path => obstacle),
            Err(error) => invalid!(content => format!("Not saved. {error}")),
        }
    };
    let message = match overridden {
        true => format!("Saved your version of {path}. Deploy to use it."),
        false => format!("That is the repository's {path}, so nothing is overridden."),
    };
    inertia::flash("toast", message)?;

    Ok(Redirect::back())
}

/// Back to the repository's version. A file the repository doesn't have is gone with it.
pub async fn destroy(
    hub: Section<Hub>,
    mut service: Service,
    Params(asked): Params<FilePath>,
) -> laravel::Result<Redirect> {
    let source = service.source().or_abort(404)?;

    if asked.path == source.path {
        let before = container_icons::wanted(&service).await?;
        git::restore_compose(&mut service).await?;
        databases::adopt_detected(&service).await?;
        container_icons::refresh_changed(&hub, &before, &service).await?;
    } else {
        git::restore_file(&service, &asked.path).await?;
    }
    inertia::flash(
        "toast",
        format!("Your version of {} is gone. Deploy to apply it.", asked.path),
    )?;

    Ok(Redirect::back())
}

async fn own(service: &Service, path: &str) -> laravel::Result<Option<ServiceFile>> {
    Ok(git::overrides(service)
        .await?
        .into_iter()
        .find(|file| file.path == path))
}

/// The commit the service was last read at, so what is edited is what its Compose file is from.
async fn checkout<'a>(reader: &'a Reader, service: &Service, source: &Source) -> Result<Checkout<'a>, GitError> {
    match service.commit.as_deref() {
        Some(commit) => reader.at(source, commit).await,
        None => reader.newest(&source.branch).await,
    }
}

/// The repository's text at `path`. Its Compose file is the one the hub keeps.
async fn original(
    service: &Service,
    source: &Source,
    checkout: &Checkout<'_>,
    path: &str,
) -> Result<Option<String>, GitError> {
    match &service.repository_compose {
        Some(compose) if path == source.path => Ok(Some(compose.clone())),
        _ => checkout.text(path).await,
    }
}
