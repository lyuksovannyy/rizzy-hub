use laravel::config::Section;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::{Backup, DatabaseBackup, HubBackup, Service};
use crate::support::backup_downloads::{self, Outgoing};

const UNFINISHED: &str = "Only a finished backup can be downloaded.";

/// The whole backup of a service as one tar, which can be uploaded again here or on another hub.
pub async fn show(hub: Section<Hub>, backup: Backup) -> laravel::Result<Response> {
    if backup.status != "succeeded" {
        return refused(UNFINISHED);
    }
    let service = Service::find_or_fail(backup.service_id).await?;

    answer(backup_downloads::whole(&backup, &service.app_name, &hub.timezone()).await?)
}

/// One database dump of it.
pub async fn dump(
    hub: Section<Hub>,
    backup: Backup,
    Params((_, file)): Params<(String, String)>,
) -> laravel::Result<Response> {
    if backup.status != "succeeded" {
        return refused(UNFINISHED);
    }
    if !backup.dump_names().contains(&file.as_str()) {
        return Err(laravel::abort(404));
    }

    answer(backup_downloads::dump(&backup, &file, &hub.timezone()).await?)
}

pub async fn database(backup: DatabaseBackup) -> laravel::Result<Response> {
    if backup.status != "succeeded" {
        return refused(UNFINISHED);
    }

    answer(backup_downloads::single(&backup.key, backup.stored_on.as_deref(), backup.size_bytes).await?)
}

/// Still sealed with the recovery key.
pub async fn hub(backup: HubBackup) -> laravel::Result<Response> {
    if backup.status != "succeeded" {
        return refused(UNFINISHED);
    }

    answer(backup_downloads::single(&backup.key, backup.stored_on.as_deref(), backup.size_bytes).await?)
}

fn answer(found: Result<Outgoing, String>) -> laravel::Result<Response> {
    match found {
        Ok(outgoing) => Ok(outgoing.into_response()),
        Err(error) => refused(&format!("The backup was not downloaded. {error}")),
    }
}

fn refused(reason: &str) -> laravel::Result<Response> {
    inertia::flash("error", reason)?;

    Ok(Redirect::back().into_response())
}
