use hub_ops::FileError;
use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::{Sometimes, invalid};
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::http::handlers::volume_files::{Place, base};
use crate::support::volume_helpers::{open, open_to_write, words};

/// The largest file that opens in the editor.
const MOST: usize = 1024 * 1024;

const NOT_TEXT: &str = "It is not a text file. Download it instead.";

#[laravel::input]
#[validate(authenticated)]
pub struct FileText {
    #[validate(required)]
    pub path: String,
    /// Empty is a file with nothing in it.
    pub content: Sometimes<Option<String>>,
    /// Of the file it was made from, so a change made meanwhile is not lost.
    #[validate(required, max_length(64))]
    pub checksum: String,
}

/// A text file for the editor, or why it doesn't open there. Never a prop: what is in it stays out
/// of the browser's history.
pub async fn show(
    hub: Section<Hub>,
    Params((server, volume)): Params<(String, String)>,
    Query(place): Query<Place>,
) -> laravel::Result<Json<Value>> {
    let refused = |error: String| Ok(Json(json!({ "content": null, "checksum": null, "error": error })));
    let (machine, volume) = match open(&hub, &server, &volume).await? {
        Ok(opened) => opened,
        Err(error) => return refused(error),
    };

    let file = match machine
        .engine
        .read_file(&volume.name, &place.path.unwrap_or_default(), MOST)
        .await
    {
        Ok(file) => file,
        Err(FileError::TooLarge) => return refused("It is larger than 1 MB. Download it instead.".into()),
        Err(error) => return refused(words(&error, &machine, &volume).await?),
    };
    match String::from_utf8(file.bytes) {
        Ok(content) if !content.contains('\0') => Ok(Json(
            json!({ "content": content, "checksum": file.checksum, "error": null }),
        )),
        _ => refused(NOT_TEXT.into()),
    }
}

pub async fn update(
    hub: Section<Hub>,
    Params((server, volume)): Params<(String, String)>,
    Valid(form): Valid<FileText>,
) -> laravel::Result<Redirect> {
    let Some(content) = form.content.present() else {
        invalid!(content => "Not saved. No text was sent.");
    };
    let content = content.as_deref().unwrap_or_default();
    if content.len() > MOST {
        invalid!(content => "Not saved. The text is larger than 1 MB.");
    }
    let (machine, volume) = match open_to_write(&hub, &server, &volume).await? {
        Ok(opened) => opened,
        Err(reason) => invalid!(content => format!("Not saved. {reason}")),
    };

    if let Err(error) = machine
        .engine
        .write_file(&volume.name, &form.path, content.as_bytes(), &form.checksum)
        .await
    {
        let reason = words(&error, &machine, &volume).await?;
        if matches!(error, FileError::Changed) {
            invalid!(checksum => format!("Not saved. {reason}"));
        }
        invalid!(content => format!("Not saved. {reason}"));
    }
    inertia::flash("toast", format!("Saved {}.", base(&form.path)))?;

    Ok(Redirect::back())
}
