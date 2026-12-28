use hub_ops::volume_files::{Entry, Existing, Listing as Files, check_file_name};
use hub_ops::{Display, FileError};
use laravel::config::Section;
use laravel::http::UploadedFile;
use laravel::inertia::{self, Page, Props};
use laravel::prelude::*;
use laravel::task;
use laravel::validation::invalid;
use serde::Serialize;

use crate::config::hub::Hub;
use crate::support::displays::Displays;
use crate::support::machines::{self, Machine, Owner, Owners};
use crate::support::volume_helpers::{self, Fetch, ask_claims, claims, open_to_write, users, wait_for, words, work_on};

/// Megabytes of one upload, all its files together.
pub const MOST_UPLOADED: usize = 500;

#[laravel::query]
pub struct Place {
    /// Inside the volume; nothing is the volume itself.
    pub path: Option<String>,
    /// `path` is a file to open in the editor, not a folder to list.
    #[default = false]
    pub edit: bool,
}

/// A container that has the volume.
#[derive(Serialize)]
pub struct User {
    container: String,
    display: Display,
    running: bool,
}

/// What is known of a volume beside its files.
#[derive(Serialize, Default)]
pub struct About {
    owner: Option<Owner>,
    used_by: Vec<User>,
    /// What a change of its files does to what runs on them.
    pub warnings: Vec<String>,
    /// Why nothing can be changed right now.
    busy: Option<String>,
}

/// The answer of the volume's machine.
#[derive(Serialize, Default)]
struct Listing {
    #[serde(flatten)]
    about: About,
    rows: Vec<Entry>,
    truncated: bool,
    /// The helper's image is on its way; the page asks again.
    fetching: bool,
    error: Option<String>,
    /// Why there is nothing to see here, however often it is asked for.
    closed: Option<String>,
}

pub async fn index(
    hub: Section<Hub>,
    Params((server, volume)): Params<(String, String)>,
    Query(place): Query<Place>,
) -> laravel::Result<Page> {
    let machine = Machine::find(&server, &hub).await?;
    let path = place.path.unwrap_or_default();
    let owner = Owners::load(&Displays::load().await?).await?.named(&volume);
    let props = Props::new()
        .with("machine", &machine)
        .with("volume", &volume)
        .with("owner", owner)
        .with("path", &path)
        .with("editing", place.edit)
        .with(
            "listing",
            inertia::defer(async move || {
                let folder = (!place.edit).then_some(path.as_str());
                listing(&hub, &machine, &volume, folder).await
            }),
        );

    Ok(inertia::render("Containers/VolumeFiles", props))
}

/// `path` is the folder whose files are wanted, if any are.
async fn listing(hub: &Hub, machine: &Machine, volume: &str, path: Option<&str>) -> laravel::Result<Listing> {
    let found = match volume_helpers::find(machine, volume).await {
        Ok(found) => found,
        Err(volume_helpers::Closed::Unanswered(error)) => {
            return Ok(Listing {
                error: Some(error),
                ..Listing::default()
            });
        }
        Err(closed) => {
            return Ok(Listing {
                closed: Some(closed.words(volume, machine)),
                ..Listing::default()
            });
        }
    };

    let files = async {
        match path {
            Some(path) => machine.engine.list_files(volume, path).await,
            None => Ok(Files::default()),
        }
    };
    let (about, files) = task::join!(told(machine, &found), files);
    let mut listing = Listing {
        about: about?,
        ..Listing::default()
    };
    match files {
        Ok(files) => {
            listing.rows = files.entries;
            listing.truncated = files.truncated;
        }
        Err(FileError::NoHelper) => match volume_helpers::fetch(machine, hub)? {
            Fetch::Running => listing.fetching = true,
            Fetch::Failed(error) => listing.error = Some(error),
        },
        Err(error) => listing.error = Some(words(&error, machine, &found).await?),
    }

    Ok(listing)
}

/// What the terminal's page says about the volume; nothing when its machine doesn't answer or it
/// may not be opened, which the terminal says itself.
pub async fn about(machine: &Machine, volume: &str) -> laravel::Result<About> {
    match volume_helpers::find(machine, volume).await {
        Ok(volume) => told(machine, &volume).await,
        Err(_) => Ok(About::default()),
    }
}

async fn told(machine: &Machine, volume: &hub_ops::inventory::Volume) -> laravel::Result<About> {
    let displays = Displays::load().await?;
    let owner = Owners::load(&displays).await?.of(&volume.name, &volume.labels);
    // Without them the files are still there to be read...
    let containers = machines::answer(machine.engine.details()).await.unwrap_or_default();
    let users = users(&volume.name, &containers);
    let busy = work_on(&claims(volume, &users)).await?.map(|work| wait_for(&work));

    Ok(About {
        owner,
        warnings: volume_helpers::warnings(&users, &displays),
        used_by: users
            .iter()
            .map(|container| User {
                container: container.name.clone(),
                display: displays.of(&container.name, &container.image, &container.labels),
                running: container.state == "running",
            })
            .collect(),
        busy,
    })
}

#[laravel::input]
#[validate(authenticated)]
pub struct NewFiles {
    #[validate(required, one_of("folder", "file", "upload"))]
    pub kind: String,
    /// The folder it goes into.
    pub path: Option<String>,
    /// Of a new folder or an empty file.
    pub file_name: Option<String>,
    pub files: Option<Vec<UploadedFile>>,
    /// Whether uploads take the place of files with their names.
    pub replace: Option<bool>,
}

pub async fn store(
    hub: Section<Hub>,
    Params((server, volume)): Params<(String, String)>,
    Valid(form): Valid<NewFiles>,
) -> laravel::Result<Redirect> {
    let folder = form.path.unwrap_or_default();
    if form.kind == "upload" {
        return upload(
            &hub,
            &server,
            &volume,
            &folder,
            &form.files.unwrap_or_default(),
            form.replace.unwrap_or_default(),
        )
        .await;
    }

    let Some(name) = form.file_name.filter(|name| !name.is_empty()) else {
        invalid!(file_name => "Type a name.");
    };
    check_new_name(&name)?;
    let (machine, volume) = match open_to_write(&hub, &server, &volume).await? {
        Ok(opened) => opened,
        Err(reason) => invalid!(file_name => reason),
    };
    let path = join(&folder, &name);
    let made = match form.kind.as_str() {
        "folder" => machine.engine.make_folder(&volume.name, &path).await,
        _ => machine.engine.make_file(&volume.name, &path).await,
    };
    if let Err(error) = made {
        invalid!(file_name => words(&error, &machine, &volume).await?);
    }
    inertia::flash("toast", format!("Created {name}."))?;

    Ok(Redirect::back())
}

/// One file after the other. What arrived before a failure stays, and the answer says so.
async fn upload(
    hub: &Hub,
    server: &str,
    volume: &str,
    folder: &str,
    files: &[UploadedFile],
    replace: bool,
) -> laravel::Result<Redirect> {
    if files.is_empty() {
        invalid!(files => "Choose a file.");
    }
    for file in files {
        if let Err(error) = check_file_name(file.client_name()) {
            invalid!(files => format!("{}: {error}", file.client_name()));
        }
    }
    let (machine, volume) = match open_to_write(hub, server, volume).await? {
        Ok(opened) => opened,
        Err(reason) => invalid!(files => reason),
    };
    let claims = match ask_claims(&machine, &volume).await {
        Ok(claims) => claims,
        Err(reason) => invalid!(files => reason),
    };
    let existing = if replace { Existing::Replace } else { Existing::Refuse };

    for (done, file) in files.iter().enumerate() {
        let name = file.client_name();
        let path = join(folder, name);
        // The hub doesn't wait for a large file, nor does the file slip in while it copies.
        let uploaded = task::select! {
            uploaded = machine.engine.upload_file(&volume.name, &path, file.path(), existing) => match uploaded {
                Ok(()) => Ok(()),
                Err(error) => Err(words(&error, &machine, &volume).await?),
            },
            work = volume_helpers::until_work(&claims) => Err(wait_for(&work)),
        };
        if let Err(reason) = uploaded {
            let before = match done {
                0 => String::new(),
                1 => format!(" {} is there.", files[0].client_name()),
                done => format!(" The {done} files before it are there."),
            };
            invalid!(files => format!("{name} was not uploaded. {reason}{before}"));
        }
    }
    let uploaded = match files {
        [file] => format!("Uploaded {}.", file.client_name()),
        files => format!("Uploaded {} files.", files.len()),
    };
    inertia::flash("toast", uploaded)?;

    Ok(Redirect::back())
}

#[laravel::input]
#[validate(authenticated)]
pub struct NewName {
    #[validate(required)]
    pub path: String,
    #[validate(required)]
    pub file_name: String,
}

pub async fn update(
    hub: Section<Hub>,
    Params((server, volume)): Params<(String, String)>,
    Valid(form): Valid<NewName>,
) -> laravel::Result<Redirect> {
    check_new_name(&form.file_name)?;
    let (machine, volume) = match open_to_write(&hub, &server, &volume).await? {
        Ok(opened) => opened,
        Err(reason) => invalid!(file_name => reason),
    };
    if let Err(error) = machine
        .engine
        .rename_file(&volume.name, &form.path, &form.file_name)
        .await
    {
        invalid!(file_name => words(&error, &machine, &volume).await?);
    }
    inertia::flash("toast", format!("Renamed {} to {}.", base(&form.path), form.file_name))?;

    Ok(Redirect::back())
}

#[laravel::input]
#[validate(authenticated)]
pub struct Deletion {
    #[validate(required)]
    pub path: String,
    /// A folder goes with everything in it only when that was asked for.
    pub everything: Option<bool>,
}

pub async fn destroy(
    hub: Section<Hub>,
    Params((server, volume)): Params<(String, String)>,
    Valid(form): Valid<Deletion>,
) -> laravel::Result<Redirect> {
    let name = base(&form.path);
    let deleted = match open_to_write(&hub, &server, &volume).await? {
        Ok((machine, volume)) => match machine
            .engine
            .delete_file(&volume.name, &form.path, form.everything.unwrap_or_default())
            .await
        {
            Ok(()) => Ok(()),
            Err(error) => Err(words(&error, &machine, &volume).await?),
        },
        Err(reason) => Err(reason),
    };
    match deleted {
        Ok(()) => inertia::flash("toast", format!("Deleted {name}."))?,
        Err(reason) => inertia::flash("error", format!("{name} was not deleted. {reason}"))?,
    }

    Ok(Redirect::back())
}

/// A name somebody typed. Nobody sees a space at its end, so one is said, not dropped.
fn check_new_name(name: &str) -> laravel::Result<()> {
    if name.trim() != name {
        invalid!(file_name => "Take away the space at the start or end of the name.");
    }
    if let Err(error) = check_file_name(name) {
        invalid!(file_name => error.to_string());
    }

    Ok(())
}

/// The last name of a path.
pub fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}
