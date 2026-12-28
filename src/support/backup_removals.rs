//! Deleting a service's backups along with the service. Their rows go with it, so what is in the
//! storages is written down before, and deleted only once the service is gone: a removal that
//! fails leaves both.

use std::time::Duration;

use laravel::task;

use crate::models::{Backup, BackupCopy, Deployment, S3Destination, Service};
use crate::support::notifications::{self, Kind, Message};
use crate::support::{agents, operations};

/// For one object. A storage that is silent for that long gets no more of them.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);

pub struct Stored {
    service: String,
    /// Where each storage has them.
    folder: String,
    objects: Vec<(S3Destination, Vec<String>)>,
}

impl Stored {
    pub async fn of(service: &Service) -> laravel::Result<Self> {
        let backups = Backup::query().filter(Backup::service_id.eq(service.id)).get().await?;
        // Also a copy that failed: parts of it may have arrived.
        let copies = BackupCopy::query()
            .filter(BackupCopy::backup_id.is_in(backups.iter().map(|backup| backup.id).collect::<Vec<_>>()))
            .get()
            .await?;
        let objects = S3Destination::by_priority()
            .await?
            .into_iter()
            .map(|destination| {
                let keys = backups
                    .iter()
                    .filter(|backup| {
                        copies
                            .iter()
                            .any(|copy| copy.backup_id == backup.id && copy.s3_destination_id == destination.id)
                    })
                    .flat_map(Backup::keys)
                    .collect::<Vec<_>>();
                (destination, keys)
            })
            .filter(|(_, keys)| !keys.is_empty())
            .collect();

        Ok(Self {
            service: service.name.clone(),
            folder: format!("rizzy-hub/{}", service.app_name),
            objects,
        })
    }

    /// Deletes them in the background, once `removal` has succeeded. None: the service is gone.
    pub fn delete_after(self, removal: Option<Deployment>) -> laravel::Result<()> {
        if self.objects.is_empty() {
            return Ok(());
        }

        task::background(async move {
            if let Some(removal) = removal
                && !agents::succeeds(&removal).await?
            {
                return Ok(());
            }
            self.delete().await
        })
    }

    /// Nothing in the hub knows them any more, so whoever asked hears where the rest is.
    async fn delete(self) -> laravel::Result<()> {
        let mut left = Vec::new();
        for (destination, keys) in &self.objects {
            if let Err(why) = empty(destination, keys).await {
                left.push(format!("{}: {why}", destination.name));
            }
        }
        if left.is_empty() {
            return Ok(());
        }

        notifications::send(Message {
            kind: Kind::Backups,
            status: "failed",
            title: format!("Backups of {} were not all deleted", self.service),
            body: Some(format!(
                "What is left is in the folder {} of the bucket; delete it there. {}",
                self.folder,
                left.join("; ")
            )),
            path: Some("/s3".into()),
        })
        .await?;

        Ok(())
    }
}

async fn empty(destination: &S3Destination, keys: &[String]) -> Result<(), String> {
    let bucket = destination.client().map_err(|error| error.to_string())?;
    for key in keys {
        match task::timeout(ANSWER_WITHIN, bucket.delete(key)).await {
            Ok(answer) => answer.map_err(|error| operations::one_line(&error.to_string()))?,
            Err(_) => return Err(format!("no answer within {} seconds", ANSWER_WITHIN.as_secs())),
        }
    }

    Ok(())
}
