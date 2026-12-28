//! Containers with the label that the hub didn't start. They are asked about like any other and
//! only reported: their answers live in the cache, because they belong to no row of the hub.

use std::collections::HashSet;

use hub_ops::compose::STACK_LABEL;
use hub_ops::inventory::hubs_part;
use hub_ops::labels::{UPDATE_LABEL, Update, wants_update};
use laravel::cache;
use laravel::task;
use laravel::time::{Timestamp, ToSpan};
use serde::{Deserialize, Serialize};

use super::{Answer, NOT_RUNNING, ask, digests_of};
use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::machines::{self, Machine};
use crate::support::registry::Registry;

/// Longer than from one night to the next, so a night that was left out doesn't empty the list.
const KEPT_HOURS: i64 = 48;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Foreign {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub version: Option<String>,
    pub detail: Option<String>,
}

/// What a machine answered when it was last asked.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForeignLook {
    pub checked_at: Timestamp,
    /// Why the machine didn't say.
    pub error: Option<String>,
    pub containers: Vec<Foreign>,
}

fn key(machine: &Machine) -> String {
    format!("foreign-updates:{}", machine.id)
}

/// What is known about the machine's other containers. None when nobody looked for two days.
pub async fn foreign_on(machine: &Machine) -> Option<ForeignLook> {
    cache::get(&key(machine)).await.unwrap_or_default()
}

pub async fn look_at_foreign(hub: &Hub, registry: &Registry) -> laravel::Result<()> {
    let ours: HashSet<String> = Service::query().pluck(Service::app_name).await?.into_iter().collect();
    for machine in Machine::all(hub).await? {
        let look = look_at(&machine, &ours, registry).await;
        if let Err(error) = cache::put(&key(&machine), &look, KEPT_HOURS.hours()).await {
            tracing::warn!(machine = machine.name, %error, "What its other containers run was not kept");
        }
    }

    Ok(())
}

async fn look_at(machine: &Machine, ours: &HashSet<String>, registry: &Registry) -> ForeignLook {
    let mut look = ForeignLook {
        checked_at: laravel::now().timestamp(),
        error: None,
        containers: Vec::new(),
    };
    let found = machines::answer(async { task::try_join!(machine.engine.images(), machine.engine.details()) }).await;
    let (images, containers) = match found {
        Ok(found) => found,
        Err(error) => {
            look.error = Some(error);
            return look;
        }
    };

    for container in containers {
        let wish = wants_update(container.labels.get(UPDATE_LABEL).map(String::as_str));
        let is_ours = hubs_part(&container.name, &container.labels).is_some()
            || container
                .labels
                .get(STACK_LABEL)
                .is_some_and(|stack| ours.contains(stack));
        if wish == Update::Off || is_ours {
            continue;
        }
        let answer = match container.state.as_str() {
            "running" => ask(registry, &container.image, digests_of(&container, &images), wish, None).await,
            _ => Answer::unknown(NOT_RUNNING),
        };
        look.containers.push(Foreign {
            id: container.id,
            name: container.name,
            image: container.image,
            state: answer.state.to_owned(),
            version: answer.version,
            detail: answer.detail,
        });
    }

    look
}
