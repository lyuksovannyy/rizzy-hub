//! Deleting a service's backups along with the service. Their rows go with it, so what is in the
//! storages is written down when the removal starts, and deleted only once the service is gone: a
//! removal that fails leaves both. A hub that restarts goes on with it from the row.

use std::time::Duration;

use laravel::db::{Builder, Json};
use laravel::model::{create, update};
use laravel::task;
use laravel::time::ToSpan;

use crate::models::{Backup, BackupCopy, BackupRemoval, Deployment, Held, S3Destination, Service};
use crate::support::notifications::{self, Kind, Message};
use crate::support::operations::{self, BEAT};

/// For one object. A storage that is silent for that long gets no more of them.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);

/// How often a removal is asked whether it is done, and for how long. `resume` takes over then.
const ASK_EVERY: Duration = Duration::from_secs(2);
const ASK_FOR: Duration = Duration::from_secs(20 * 60);

/// A removal has succeeded a moment before the service's row goes. One that is still there after
/// this many minutes stays: the hub died in between.
const ROW_GOES_WITHIN: i64 = 10;

/// What the storages have of a service, read while its rows are there.
pub struct Stored(Vec<Held>);

impl Stored {
    pub async fn of(service: &Service) -> laravel::Result<Self> {
        let backups = Backup::query().filter(Backup::service_id.eq(service.id)).get().await?;
        // Also a copy that failed: parts of it may have arrived.
        let copies = BackupCopy::query()
            .filter(BackupCopy::backup_id.is_in(backups.iter().map(|backup| backup.id).collect::<Vec<_>>()))
            .get()
            .await?;
        let held = S3Destination::by_priority()
            .await?
            .into_iter()
            .map(|destination| Held {
                keys: backups
                    .iter()
                    .filter(|backup| {
                        copies
                            .iter()
                            .any(|copy| copy.backup_id == backup.id && copy.s3_destination_id == destination.id)
                    })
                    .flat_map(Backup::keys)
                    .collect(),
                destination_id: destination.id,
                destination: destination.name,
            })
            .filter(|held| !held.keys.is_empty())
            .collect();

        Ok(Self(held))
    }
}

/// Deletes what was `stored` once `removal` has succeeded; without a removal the service is gone
/// already. None leaves the backups, whatever an earlier removal that failed was asked for.
pub async fn follow(service: &Service, removal: Option<&Deployment>, stored: Option<Stored>) -> laravel::Result<()> {
    BackupRemoval::query()
        .filter(BackupRemoval::service_id.eq(service.id))
        .filter(BackupRemoval::runner.is_null())
        .delete()
        .await?;
    let Some(Stored(held)) = stored.filter(|stored| !stored.0.is_empty()) else {
        return Ok(());
    };

    let asked = create!(BackupRemoval {
        service_id: service.id,
        deployment_id: removal.map(|removal| removal.id),
        service_name: &service.name,
        folder: format!("rizzy-hub/{}", service.app_name),
        objects: Json(held),
    })
    .await?;
    let deadline = tokio::time::Instant::now() + ASK_FOR;
    task::background(async move {
        while !settle(asked.id).await? && tokio::time::Instant::now() < deadline {
            task::sleep(ASK_EVERY).await;
        }
        Ok(())
    })
}

/// Goes on where a stopped hub process left off. For the scheduler.
pub async fn resume() -> laravel::Result<()> {
    for id in BackupRemoval::query().pluck(BackupRemoval::id).await? {
        settle(id).await?;
    }

    Ok(())
}

/// Deletes the backups if their service is gone. False while that, or whoever deletes them already,
/// isn't done.
async fn settle(id: u64) -> laravel::Result<bool> {
    let Some(removal) = BackupRemoval::find(id).await? else {
        return Ok(true);
    };
    if let Some(runner) = removal.runner.as_deref()
        && !operations::is_cut_off(Some(runner), removal.heartbeat_at, removal.updated_at)
    {
        return Ok(false);
    }
    if Service::find(removal.service_id).await?.is_some() {
        let goes_on = match removal.deployment_id {
            Some(deployment) => {
                let just_now = laravel::now().timestamp() - ROW_GOES_WITHIN.minutes();
                let is_going = Deployment::status.eq("succeeded") & Deployment::finished_at.ge(just_now);
                Deployment::query()
                    .filter(Deployment::id.eq(deployment))
                    .filter(Deployment::is_unfinished() | is_going)
                    .exists()
                    .await?
            }
            None => false,
        };
        // It failed, or its row went just now, with the service's: the next look finds that gone.
        if !goes_on && Service::find(removal.service_id).await?.is_some() {
            removal.delete().await?;
            return Ok(true);
        }
        return Ok(false);
    }

    let runner = operations::runner();
    let as_seen = BackupRemoval::query()
        .filter(BackupRemoval::id.eq(id))
        .filter(BackupRemoval::runner.eq(removal.runner.clone()));
    let claimed = update!(as_seen {
        runner: Some(runner.clone()),
        heartbeat_at: laravel::now(),
    })
    .await?;
    if claimed == 0 {
        return Ok(false);
    }

    let row = BackupRemoval::query()
        .filter(BackupRemoval::id.eq(id))
        .filter(BackupRemoval::runner.eq(Some(runner.clone())));
    let work = async {
        let mut left = Vec::new();
        for held in &removal.objects.0 {
            if let Err(why) = empty(held, &row).await {
                left.push(format!("{}: {why}", held.destination));
            }
        }
        finish(&row, &removal, left).await
    };
    operations::alive(Some(runner), BEAT, || beat(&row), work).await?;

    Ok(true)
}

async fn beat(row: &Builder<BackupRemoval>) -> laravel::Result<()> {
    update!(row.clone() {
        heartbeat_at: laravel::now()
    })
    .await?;

    Ok(())
}

/// Nothing in the hub knows them any more, so whoever asked hears where the rest is.
async fn finish(row: &Builder<BackupRemoval>, removal: &BackupRemoval, left: Vec<String>) -> laravel::Result<()> {
    if row.clone().delete().await? == 0 || left.is_empty() {
        return Ok(());
    }

    notifications::send(Message {
        kind: Kind::Backups,
        status: "failed",
        title: format!("Backups of {} were not all deleted", removal.service_name),
        body: Some(format!(
            "What is left is in the folder {} of the bucket; delete it there. {}",
            removal.folder,
            left.join("; ")
        )),
        path: Some("/s3".into()),
    })
    .await?;

    Ok(())
}

async fn empty(held: &Held, row: &Builder<BackupRemoval>) -> Result<(), String> {
    let bucket = S3Destination::find(held.destination_id)
        .await
        .map_err(|error| error.to_string())?
        .ok_or("the hub no longer knows this destination")?
        .client()
        .map_err(|error| error.to_string())?;
    for key in &held.keys {
        operations::still_owned(row).await?;
        match task::timeout(ANSWER_WITHIN, bucket.delete(key)).await {
            Ok(answer) => answer.map_err(|error| operations::one_line(&error.to_string()))?,
            Err(_) => return Err(format!("no answer within {} seconds", ANSWER_WITHIN.as_secs())),
        }
    }

    Ok(())
}
