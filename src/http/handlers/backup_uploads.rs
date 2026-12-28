use laravel::config::Section;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::backup_compare::Level;
use crate::support::backup_uploads::{self, Incomplete, PART_SIZE, Refusal, Upload};

type Answer = laravel::Result<(StatusCode, Json<Value>)>;

#[laravel::input]
#[validate(authenticated)]
pub struct NewUpload {
    /// In bytes.
    #[validate(required)]
    pub size: u64,
}

/// Makes room for a backup that is about to be sent in parts.
pub async fn store(hub: Section<Hub>, service: Service, Valid(form): Valid<NewUpload>) -> Answer {
    match backup_uploads::begin(&hub, &service, form.size).await? {
        Ok(upload) => Ok((
            StatusCode::CREATED,
            Json(json!({ "upload": upload.uuid, "part": PART_SIZE })),
        )),
        Err(error) => refused(&error),
    }
}

/// How far it has come, to go on after a break and to follow the hub's own part of the work.
pub async fn show(hub: Section<Hub>, Params(upload): Params<String>) -> Answer {
    progress(&find(&hub, &upload).await?).await
}

#[laravel::query]
pub struct Place {
    pub offset: u64,
}

/// Takes the bytes that go on where the file ends. Anything else is answered with where that is.
pub async fn update(
    hub: Section<Hub>,
    Params(upload): Params<String>,
    Query(place): Query<Place>,
    request: Request,
) -> Answer {
    let upload = find(&hub, &upload).await?;
    let bytes = request.content().cloned().unwrap_or_default();

    match upload.add(place.offset, &bytes).await? {
        Ok(()) => progress(&upload).await,
        Err(Refusal::Offset(received)) => Ok((StatusCode::CONFLICT, Json(json!({ "received": received })))),
        Err(Refusal::Unusable(error)) => {
            upload.forget().await;
            refused(&error)
        }
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct Completion {
    /// The worst difference between the backup and the service that was agreed to.
    #[validate(one_of("none", "slight", "major"))]
    pub accepts: Option<String>,
}

/// Everything was sent. The hub reads it through and stores it, which `show` tells about. One that
/// differs more than was agreed to waits, and is answered with how.
pub async fn complete(hub: Section<Hub>, Params(upload): Params<String>, Valid(form): Valid<Completion>) -> Answer {
    let accepts = form.accepts.as_deref().and_then(Level::parse).unwrap_or(Level::None);

    match find(&hub, &upload).await?.complete(&hub, accepts).await? {
        Ok(()) => Ok((StatusCode::ACCEPTED, Json(json!({})))),
        Err(Incomplete::Differs(comparison)) => Ok((StatusCode::CONFLICT, Json(json!({ "comparison": comparison })))),
        Err(Incomplete::Refused(error)) => refused(&error),
    }
}

pub async fn destroy(hub: Section<Hub>, Params(upload): Params<String>) -> laravel::Result<StatusCode> {
    find(&hub, &upload).await?.forget().await;

    Ok(StatusCode::NO_CONTENT)
}

async fn find(hub: &Hub, upload: &str) -> laravel::Result<Upload> {
    let Ok(uuid) = upload.parse::<Uuid>() else {
        return Err(laravel::abort(404));
    };

    backup_uploads::find(hub, uuid)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

/// A file that will never be a backup is let go at once.
async fn progress(upload: &Upload) -> Answer {
    match upload.progress().await? {
        Ok(progress) => Ok((StatusCode::OK, Json(serde_json::to_value(progress)?))),
        Err(error) => refused(&error),
    }
}

fn refused(error: &str) -> Answer {
    Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "error": error }))))
}
