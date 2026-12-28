//! What services and databases are doing by the health watch's last look. Their own `status` is only what
//! its last deploy left behind: a container that died since doesn't change it.

use std::collections::{HashMap, HashSet};

use hub_ops::host::ContainerSample;
use laravel::time::{Timestamp, ToSpan};
use serde::Serialize;
use serde_json::{Value, json};

use crate::models::{Database, Deployment, HealthProblem, ServerSample, Service};
use crate::support::displays::Displays;
use crate::support::health_watch::{idle, missing};
use crate::support::notifications::Kind;

/// Three missed looks: the machine is silent or the scheduler doesn't run.
const STALE_MINUTES: i64 = 15;

/// The last look at every machine, read once for a whole page.
pub struct LiveStatuses {
    machines: HashMap<Option<u64>, Machine>,
    /// Containers the watch found in trouble, already without the ones that are down on purpose.
    troubled: HashSet<(Option<u64>, String)>,
    /// Services that something other than a deploy is being done to, by `app_name`. Their own status
    /// says "deploying" meanwhile, or still what it was before.
    under_way: HashMap<String, &'static str>,
    /// Empty while nothing is in trouble: only trouble names a container.
    displays: Displays,
}

struct Machine {
    at: Timestamp,
    containers: Vec<ContainerSample>,
}

/// The status to show for a service or database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The stored one, unless the containers of a service that should run say otherwise: `down`,
    /// `missing`, `partial`, `unhealthy` or `restarting`.
    pub status: String,
    /// The look that confirms or corrects it; none when there was none since the last change.
    pub seen: Option<Seen>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Seen {
    pub at: Timestamp,
    /// Too long ago to pass for now, so the page has to say when it was.
    pub stale: bool,
    /// What is wrong, by the display names or else the services in the Compose file.
    pub detail: Option<String>,
}

/// A service or database as its page gets it: with the status to show, and the look behind it.
pub fn row(record: &impl Serialize, shown: Shown) -> Value {
    let mut row = json!(record);
    row["status"] = shown.status.into();
    row["seen"] = json!(shown.seen);

    row
}

async fn under_way() -> laravel::Result<HashMap<String, &'static str>> {
    let mut found = HashMap::new();
    for deployment in Deployment::query().filter(Deployment::is_unfinished()).get().await? {
        let doing = match deployment.action.as_str() {
            "stop" => "stopping",
            "restore" => "restoring",
            "remove" => "removing",
            _ => continue,
        };
        if let Some(service) = Service::find(deployment.service_id).await? {
            found.insert(service.app_name, doing);
        }
    }

    Ok(found)
}

impl LiveStatuses {
    pub async fn load() -> laravel::Result<Self> {
        let machines = ServerSample::latest_with_containers()
            .await?
            .into_iter()
            .map(|sample| {
                let containers = sample.containers.map(|containers| containers.0).unwrap_or_default();
                let at = sample.created_at;
                (sample.server_id, Machine { at, containers })
            })
            .collect();
        let troubled: HashSet<_> = HealthProblem::query()
            .filter(HealthProblem::kind.eq(Kind::Containers))
            // One that looked fine since is kept to see whether that lasts.
            .filter(HealthProblem::good_samples.eq(0))
            .get()
            .await?
            .into_iter()
            .map(|problem| (problem.server_id, problem.subject))
            .collect();
        let displays = match troubled.is_empty() {
            true => Displays::default(),
            false => Displays::load().await?,
        };

        Ok(Self {
            machines,
            troubled,
            under_way: under_way().await?,
            displays,
        })
    }

    pub fn of(&self, service: &Service) -> Shown {
        self.shown(
            service.server_id,
            &service.app_name,
            &service.status,
            service.updated_at,
        )
    }

    /// One the hub runs on its own. A database inside a Compose file is part of its service.
    pub fn of_database(&self, database: &Database) -> Shown {
        self.shown(
            database.server_id,
            &database.container,
            &database.status,
            database.updated_at,
        )
    }

    /// One `container` of a service, which `of` judges together with the others.
    pub fn of_part(&self, service: &Service, container: &str) -> Shown {
        let whole = self.of(service);
        let Some(seen) = &whole.seen else {
            return whole;
        };
        let part = self
            .machines
            .get(&service.server_id)
            .and_then(|machine| machine.containers.iter().find(|part| part.name == container));
        let status = match part {
            None if whole.status == "missing" => "missing",
            // The file has it, and nothing was deployed from that yet.
            None => "new",
            Some(part) if part.uninspected => {
                return Shown {
                    status: service.status.clone(),
                    seen: None,
                };
            }
            Some(part) if self.troubled.contains(&(service.server_id, part.name.clone())) => {
                if part.keeps_restarting {
                    "restarting"
                } else if part.is_running() && part.unhealthy {
                    "unhealthy"
                } else {
                    "down"
                }
            }
            // It was told to end, or not to start again.
            Some(part) if !part.is_running() && !part.should_run() => "stopped",
            Some(_) => "running",
        };

        Shown {
            status: status.to_owned(),
            seen: Some(Seen {
                detail: None,
                ..seen.clone()
            }),
        }
    }

    /// The status to show, for a page that reads only these columns. `name` is a service's `app_name`
    /// or a database's `container`.
    pub fn shown(&self, server_id: Option<u64>, name: &str, status: &str, changed_at: Timestamp) -> Shown {
        let stored = |seen| Shown {
            status: status.to_owned(),
            seen,
        };
        if let Some(doing) = self.under_way.get(name) {
            return Shown {
                status: (*doing).to_owned(),
                seen: None,
            };
        }
        // A look from before the last change, such as a deploy, says nothing about what runs now.
        let Some(machine) = self.machines.get(&server_id).filter(|machine| machine.at >= changed_at) else {
            return stored(None);
        };
        if status != "running" {
            return stored(None);
        }

        let is_own = |container: &ContainerSample| {
            [&container.stack, &container.database]
                .iter()
                .any(|of| of.as_deref() == Some(name))
        };
        // One of those the engine told nothing about may be its own.
        if !machine.containers.iter().any(is_own) && machine.containers.iter().any(|c| c.uninspected) {
            return stored(None);
        }

        let has_trouble = |name: &str| self.troubled.contains(&(server_id, name.to_owned()));
        let own: Vec<_> = machine
            .containers
            .iter()
            .filter(|container| is_own(container))
            .filter(|container| container.is_running() || container.should_run())
            .collect();
        let bad: Vec<_> = own.iter().filter(|container| has_trouble(&container.name)).collect();
        let names = bad
            .iter()
            .map(|container| self.displays.part(name, &container.name))
            .collect::<Vec<_>>()
            .join(", ");
        // A database is its one container, whose name says nothing new.
        let names = (names != name).then_some(names);

        let (status, detail) = if has_trouble(&missing(name)) {
            ("missing", Some("none of its containers exist any more".to_owned()))
        } else if has_trouble(&idle(name)) {
            let ended: Vec<_> = machine
                .containers
                .iter()
                .filter(|container| is_own(container))
                .map(|container| self.displays.part(name, &container.name))
                .collect();
            ("down", Some(ended.join(", ")).filter(|names| names != name))
        } else if bad.is_empty() {
            ("running", None)
        } else if bad.iter().all(|container| container.keeps_restarting) {
            ("restarting", names)
        } else if bad
            .iter()
            .all(|container| container.is_running() && container.unhealthy)
        {
            ("unhealthy", names)
        } else if bad.len() == own.len() {
            ("down", names)
        } else {
            let detail = format!(
                "{} of {} containers in trouble ({})",
                bad.len(),
                own.len(),
                names.unwrap_or_default()
            );
            ("partial", Some(detail))
        };

        Shown {
            status: status.to_owned(),
            seen: Some(Seen {
                at: machine.at,
                stale: machine.at < laravel::now().timestamp() - STALE_MINUTES.minutes(),
                detail,
            }),
        }
    }
}
