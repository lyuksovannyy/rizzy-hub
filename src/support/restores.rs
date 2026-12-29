//! Restores of a service's volumes from a backup.
//!
//! Everything is downloaded, read to its end and unpacked beside the present data before any of that
//! is replaced. Until then a restore that fails starts the containers it stopped, and the service goes
//! on as it was. Then the restored files take the place of the present ones by renames, the containers
//! are removed, and a deploy starts the service with what is saved.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hub_ops::proxy::Protocol;
use hub_ops::{Action, Containers, Standstill, archive};
use laravel::db;
use laravel::model::update;
use laravel::task;

use crate::config::hub::Hub;
use crate::models::{
    Backup, Database, DatabaseBackup, Deployment, S3Destination, Server, Service, ServiceDomain, parse_env,
};
use crate::support::backup_compare::{self, Level};
use crate::support::backups::{self, archive_path, copies_in_order, human_size};
use crate::support::database_backups;
use crate::support::deploys::{self, End, Ending, Left, Trigger};
use crate::support::operations::{self, BEAT};
use crate::support::proxy_ports::{self, Finding};
use crate::support::{databases, rollout_recovery};

/// Restores a backup onto `server` (None = the hub's own machine) and deploys the service there.
/// Restoring onto another server moves the service once all of it is there; whatever still runs on
/// the old one stays. `accepts` is the worst difference between the two that was agreed to: somebody may
/// save the service meanwhile, so it is compared again before anything is touched.
pub async fn restore(
    backup: &Backup,
    server: Option<&Server>,
    accepts: Level,
    hub: Hub,
) -> laravel::Result<Deployment> {
    restore_if_free(backup, server, accepts, hub)
        .await?
        .ok_or_else(|| laravel::Error::msg("The service is busy with another operation"))
}

/// `restore`, or `None` when something else is going on or the backup is being deleted. A deploy that waits for the service's old
/// machine is no obstacle on another one: it is given up once the service moves.
pub async fn restore_if_free(
    backup: &Backup,
    server: Option<&Server>,
    accepts: Level,
    hub: Hub,
) -> laravel::Result<Option<Deployment>> {
    let service = Service::find_or_fail(backup.service_id).await?;
    let server_id = server.map(|server| server.id);
    let gives_up = (service.server_id != server_id).then_some("Given up: the service was restored on another machine.");

    begin(&service, backup, server_id, gives_up, accepts, hub).await
}

/// With `gives_up`, the service's deploy that waits for its machine is no obstacle, and ends with that
/// reason once the restore is sure to work. Until then the hub may still finish it.
async fn begin(
    service: &Service,
    backup: &Backup,
    server_id: Option<u64>,
    gives_up: Option<&'static str>,
    accepts: Level,
    hub: Hub,
) -> laravel::Result<Option<Deployment>> {
    let stuck = match gives_up {
        Some(_) => rollout_recovery::stuck_id(service).await?,
        None => None,
    };
    let claimed = deploys::claim_beside(stuck, service, "restore", Trigger::Manual).await?;
    let Some(deployment) = claimed else {
        return Ok(None);
    };
    if backups::is_going(backup).await? {
        deployment.delete().await?;
        return Ok(None);
    }

    let (started, backup_id) = (deployment.clone(), backup.id);
    task::background(Box::pin(async move {
        operations::alive(
            started.runner.clone(),
            BEAT,
            || deploys::beat(&started),
            run(started.clone(), backup_id, server_id, gives_up, accepts, hub),
        )
        .await
    }))?;

    Ok(Some(deployment))
}

async fn run(
    mut deployment: Deployment,
    backup_id: u64,
    server_id: Option<u64>,
    gives_up: Option<&'static str>,
    accepts: Level,
    hub: Hub,
) -> laravel::Result<()> {
    let backup = Backup::find_or_fail(backup_id).await?;
    let mut service = Service::find_or_fail(backup.service_id).await?;
    if !deploys::begin(&deployment).await? {
        return Ok(());
    }

    let mut restoring = Restoring {
        containers: Server::containers_for(server_id, &hub).await?,
        machine: machine_name(server_id).await?,
        server_id,
        moves: service.server_id != server_id,
        gives_up,
        workdir: hub.data_dir().join("restores").join(deployment.id.to_string()),
        service: &service,
        deployment: &deployment,
        backup: &backup,
        accepts,
        hub: &hub,
        log: String::new(),
        stopped: Vec::new(),
        staged: Vec::new(),
        made: Vec::new(),
        swapped: None,
    };
    // Boxed, and so are its large parts: together they would not fit on a thread's stack.
    let outcome = Box::pin(restoring.attempt()).await;
    let _ = tokio::fs::remove_dir_all(&restoring.workdir).await;
    if let Err(error) = outcome {
        let is_lost = deploys::keep(&deployment).await.is_err();
        if is_lost {
            tracing::warn!(
                deployment = deployment.id,
                "A restore stopped after it had been given up as cut off"
            );
            return Ok(());
        }
        let ending = restoring.call_off(error).await?;
        let log = restoring.log;
        deploys::record_end(deploys::owned(&deployment), &mut deployment, ending, log).await?;

        return deploys::run_waiting(service.id, hub).await;
    }
    let log = restoring.log;

    if service.server_id != server_id && !move_to(&mut service, server_id, &deployment, gives_up).await? {
        tracing::warn!(
            deployment = deployment.id,
            "A restore did not move its service: it had been given up as cut off"
        );
        return Ok(());
    }
    // Recorded before the restore ends, so nobody finds the service free in between...
    let follow_up = deploys::record_queued(&service, deploys::Action::Deploy.name(), Trigger::Restore).await?;
    if !deploys::end(&mut deployment, Ok(()), log).await? {
        tracing::warn!(
            deployment = deployment.id,
            "A restore ended after it had been given up as cut off"
        );
        follow_up.delete().await?;
        return Ok(());
    }

    task::background(deploys::running(follow_up.id, deploys::Action::Deploy, hub))
}

/// The service moves and the deploy that waits for its old machine ends, or neither happens. That is
/// so when the restore was given up meanwhile, and then the answer is false.
async fn move_to(
    service: &mut Service,
    server_id: Option<u64>,
    deployment: &Deployment,
    gives_up: Option<&str>,
) -> laravel::Result<bool> {
    let moved = db::transaction(async |_| {
        // First, because it holds the row against whoever would give it up, and the sign of life
        // keeps them from it until the restore has ended.
        update!(deploys::owned(deployment) {
            changed: Some(true),
            heartbeat_at: laravel::now(),
        })
        .await?;
        if !deploys::owned(deployment).exists().await? {
            return Ok(false);
        }
        if let Some(reason) = gives_up {
            rollout_recovery::abandon(service, reason).await?;
        }
        // A deploy from before the hub wrote down where it ran something says nothing about the machine
        // the service comes to, and a file that says nothing holds no port.
        let presumed = Deployment::query()
            .filter(Deployment::service_id.eq(service.id))
            .filter(Deployment::server_id.is_null())
            .filter(Deployment::compose.is_null())
            .filter(Deployment::action.eq("deploy"));
        update!(presumed {
            presumed_compose: Some(""),
            presumed_env: None::<String>,
        })
        .await?;
        let row = Service::query().filter(Service::id.eq(service.id));
        update!(row { server_id }).await?;

        Ok(true)
    })
    .await?;
    service.refresh().await?;

    Ok(moved)
}

pub(crate) async fn machine_name(server_id: Option<u64>) -> laravel::Result<String> {
    let server = Server::machine(server_id).await?;

    Ok(server.map_or_else(|| "This machine".to_owned(), |server| server.name))
}

/// A restore under way, and what it would have to put back.
struct Restoring<'a> {
    containers: Containers,
    machine: String,
    server_id: Option<u64>,
    /// That is another machine than the service's own, whose containers it leaves alone.
    moves: bool,
    /// Why a deploy that waits for the service's machine ends, once this can't fail any more.
    gives_up: Option<&'static str>,
    workdir: PathBuf,
    service: &'a Service,
    deployment: &'a Deployment,
    backup: &'a Backup,
    accepts: Level,
    hub: &'a Hub,
    log: String,
    /// The containers that ran, in the order they were stopped.
    stopped: Vec<String>,
    /// The volumes that may hold unpacked files beside their own.
    staged: Vec<String>,
    /// The volumes that weren't there before.
    made: Vec<String>,
    /// The volumes whose files were replaced, once that began.
    swapped: Option<Vec<String>>,
}

impl Restoring<'_> {
    async fn attempt(&mut self) -> Result<(), String> {
        // Before anybody waits for a download in vain.
        Box::pin(self.check_ports()).await?;
        let volumes: Vec<String> = self.backup.volume_names().into_iter().map(str::to_owned).collect();
        tokio::fs::create_dir_all(&self.workdir)
            .await
            .map_err(|e| e.to_string())?;

        let needed = self.download(&volumes).await?;
        deploys::keep(self.deployment).await?;
        self.containers
            .ensure_helper(&self.hub.containers())
            .await
            .map_err(|error| format!("{} has no helper image to unpack with: {error}", self.machine))?;

        self.compare().await?;
        // The machine answers and has what this needs, so from here on nobody else may work on it. One
        // that is left behind can still finish its deploy until the service moves.
        if let Some(reason) = self.gives_up.filter(|_| !self.moves) {
            rollout_recovery::abandon(self.service, reason)
                .await
                .map_err(|e| e.to_string())?;
        }

        let existing = self.stop(&volumes).await?;
        for volume in &volumes {
            self.stage(volume, needed[volume]).await?;
        }
        self.compare().await?;
        // Unpacking takes long enough for somebody to start one by hand.
        self.rest().await?;
        self.swap(&volumes).await?;
        for container in &existing {
            self.say(&format!("▸ Remove {container}")).await?;
            self.containers
                .act(container, Action::Remove)
                .await
                .map_err(|e| e.to_string())?;
        }

        self.say("▸ Deploying with the restored volumes").await
    }

    /// Adds a line to the log and shows it. An error once the restore was given up.
    async fn say(&mut self, line: &str) -> Result<(), String> {
        self.log.push_str(&format!("{line}\n"));

        deploys::save_log(self.deployment, &self.log).await
    }

    /// Takes the archives from the first destination, by priority, that holds them all whole, and
    /// answers with the room each takes once it is unpacked.
    async fn download(&mut self, volumes: &[String]) -> Result<BTreeMap<String, u64>, String> {
        let copies = copies_in_order(self.backup.id).await.map_err(|e| e.to_string())?;
        let mut damaged = Vec::new();

        for (copy, destination) in copies {
            if copy.status != "succeeded" {
                continue;
            }
            self.log.push_str(&format!("▸ Download from {}\n", destination.name));
            match download_from(&destination, self.backup, volumes, &self.workdir).await {
                Ok(size) => self.log.push_str(&format!("  {}\n", human_size(size))),
                Err(error) => {
                    self.log.push_str(&format!("  ! {error}\n"));
                    continue;
                }
            }
            self.say("▸ Check the archives").await?;
            match self.check(volumes).await {
                Ok(needed) => return Ok(needed),
                Err(error) => {
                    self.log.push_str(&format!("  ! {error}\n"));
                    damaged.push(format!("{}: {error}", destination.name));
                }
            }
        }

        Err(match damaged.is_empty() {
            true => "No destination could provide this backup.".into(),
            false => format!("No destination has a whole copy of this backup. {}", damaged.join(" ")),
        })
    }

    /// Reads every archive to its end and answers with the room each takes once it is unpacked.
    async fn check(&self, volumes: &[String]) -> Result<BTreeMap<String, u64>, String> {
        let identity = self.backup.identity.as_ref().map(|identity| &identity.0);
        let archives: Vec<(String, PathBuf, Option<u64>)> = volumes
            .iter()
            .enumerate()
            .map(|(at, volume)| {
                // The row and the manifest list the same volumes in the same order.
                let size = identity.and_then(|identity| Some(identity.volumes.get(at)?.size));
                (volume.clone(), archive_path(&self.workdir, volume), size)
            })
            .collect();

        tokio::task::spawn_blocking(move || {
            archives
                .into_iter()
                .map(|(volume, path, size)| match whole(&path, size) {
                    Ok(bytes) => Ok((volume, bytes)),
                    Err(error) => Err(format!("{volume}: {error}")),
                })
                .collect()
        })
        .await
        .map_err(|e| e.to_string())?
    }

    /// Whether the deploy that follows would be refused for its ports, or could not read the file. By then
    /// the containers are gone, so that is asked while they still run. On another machine its names lead to
    /// whoever has their ports there, also where it publishes none of them.
    async fn check_ports(&self) -> Result<(), String> {
        let mut service = Service::find_or_fail(self.service.id)
            .await
            .map_err(|e| e.to_string())?;
        service.server_id = self.server_id;
        let (compose, env) = Box::pin(deploys::brought_up_to_date(&service))
            .await
            .map_err(|e| e.to_string())?;
        service.compose = compose;
        let links = databases::links(&service).await.map_err(|e| e.to_string())?;
        let stack = links
            .stack_from(&service, &service.compose, parse_env(&env))
            .map_err(|e| e.to_string())?;
        deploys::check_ports(&service, &stack).await?;
        if !self.moves {
            return Ok(());
        }

        let names = ServiceDomain::query()
            .filter(ServiceDomain::service_id.eq(service.id))
            .filter(ServiceDomain::managed.eq(false))
            .order_by(ServiceDomain::id.asc());
        for name in names.get().await.map_err(|e| e.to_string())? {
            let Some((port, protocol)) = u16::try_from(name.port).ok().zip(Protocol::parse(&name.protocol)) else {
                continue;
            };
            let found = Box::pin(proxy_ports::finding_for_name(&service, port, protocol, None))
                .await
                .map_err(|e| e.to_string())?;
            if let Some(finding) = found.filter(Finding::is_error) {
                return Err(format!(
                    "{} The name {} would lead there: give it another port first.",
                    finding.message, name.hostname
                ));
            }
        }

        Ok(())
    }

    /// Holds the backup, and what the deploy after it needs, against the service as it is saved at this
    /// moment.
    async fn compare(&self) -> Result<(), String> {
        let service = Service::find_or_fail(self.service.id)
            .await
            .map_err(|e| e.to_string())?;
        let comparison = backup_compare::with_service(self.backup, &service)
            .await
            .map_err(|e| e.to_string())??;
        if comparison.level > self.accepts {
            return Err(format!(
                "{} was changed since this restore was agreed to. {}",
                service.name,
                comparison.reasons()
            ));
        }

        Box::pin(self.check_ports()).await
    }

    /// Stops what runs, or would start again by itself, and answers with every container the service
    /// has there.
    async fn stop(&mut self, volumes: &[String]) -> Result<Vec<String>, String> {
        // From here on, a hub that stops leaves containers down.
        update!(deploys::owned(self.deployment) { changed: Some(!self.moves) })
            .await
            .map_err(|e| e.to_string())?;
        deploys::keep(self.deployment).await?;
        self.containers
            .remove_helpers(volumes)
            .await
            .map_err(|e| e.to_string())?;

        self.rest().await
    }

    async fn rest(&mut self) -> Result<Vec<String>, String> {
        let containers = self.containers.clone();
        let mut standstill = Standstill::of(&containers, &self.service.app_name);

        loop {
            let moving = standstill.moving().await?;
            if moving.is_empty() {
                return Ok(standstill.all);
            }
            for container in moving {
                self.say(&format!("▸ Stop {container}")).await?;
                // Also one whose stop fails: it may still go down later.
                if !self.stopped.contains(&container) {
                    self.stopped.push(container.clone());
                }
                containers
                    .act(&container, Action::Stop)
                    .await
                    .map_err(|e| e.to_string())?;
            }
        }
    }

    /// Unpacks a volume's archive beside what it holds.
    async fn stage(&mut self, volume: &str, needed: u64) -> Result<(), String> {
        self.say(&format!("▸ Unpack {volume} beside the present data")).await?;
        if self
            .containers
            .make_volume(volume, &self.service.app_name)
            .await
            .map_err(|e| e.to_string())?
        {
            self.made.push(volume.to_owned());
        }
        self.staged.push(volume.to_owned());
        let room = self.containers.room_beside(volume).await.map_err(|e| e.to_string())?;
        if room < needed {
            return Err(format!(
                "{} has {} left, and {volume} needs {} beside the present data.",
                self.machine,
                human_size(room),
                human_size(needed)
            ));
        }

        self.containers
            .stage_volume(volume, &archive_path(&self.workdir, volume))
            .await
            .map_err(|error| format!("{volume} was not unpacked: {error}"))
    }

    /// Puts the unpacked files in the place of the present ones. There is no way back from the
    /// first one on.
    async fn swap(&mut self, volumes: &[String]) -> Result<(), String> {
        deploys::keep(self.deployment).await?;

        for volume in volumes {
            self.say(&format!("▸ Replace the files of {volume}")).await?;
            // Whoever reads there would get old and restored files mixed. Only now, because the swap
            // before this one can take minutes.
            self.containers
                .remove_helpers(std::slice::from_ref(volume))
                .await
                .map_err(|error| match self.swapped.as_deref() {
                    None => error.to_string(),
                    Some(done) => format!(
                        "The files of {volume} were not replaced: {error}. The backup is in place in {}. Restore again.",
                        done.join(", ")
                    ),
                })?;
            self.swapped.get_or_insert_default();
            let swapped = self.containers.swap_staged(volume).await;
            if let Err(error) = swapped {
                let done = self.swapped.as_deref().unwrap_or_default();
                let before = match done {
                    [] => String::new(),
                    done => format!(" The backup is in place in {}.", done.join(", ")),
                };
                return Err(format!(
                    "The files of {volume} were not replaced: {error}.{before} Restore again."
                ));
            }
            self.swapped.get_or_insert_default().push(volume.clone());
            if let Ok(false) = swapped {
                self.log.push_str(&format!(
                    "! The files from before the restore could not be deleted. They are still in .rizzy-old of {volume}.\n"
                ));
            }
        }

        Ok(())
    }

    /// Ends a restore that failed. Before the first file was replaced, everything goes back to how
    /// it was.
    async fn call_off(&mut self, error: String) -> laravel::Result<Ending> {
        if self.moves && self.swapped.is_some() {
            return Ok(self.stays(error));
        }
        if self.swapped.is_some() {
            return Ok(Ending {
                end: End::Failed {
                    reason: error,
                    left: String::new(),
                    still_runs: false,
                },
                service_status: Some("failed".into()),
                changed: None,
            });
        }

        for volume in &self.staged {
            if let Err(error) = self.containers.unstage(volume).await {
                self.log.push_str(&format!(
                    "! The next restore or backup removes what was unpacked in {volume}: {error}\n"
                ));
            }
        }
        // One that stays holds its volume, and then the removal says so.
        let _ = self.containers.remove_helpers(&self.made).await;
        for volume in &self.made {
            if let Err(error) = self.containers.remove_volume(volume).await {
                self.log
                    .push_str(&format!("! The new, empty volume {volume} stays: {error}\n"));
            }
        }
        let mut down = Vec::new();
        for container in self.stopped.iter().rev() {
            self.log.push_str(&format!("▸ Start {container}\n"));
            if let Err(error) = self.containers.act(container, Action::Start).await {
                self.log.push_str(&format!("  ! {error}\n"));
                down.push(container.as_str());
            }
        }

        let reason = format!("Nothing was changed: {error}");
        if !down.is_empty() {
            return Ok(Ending {
                end: End::Failed {
                    reason,
                    left: format!("The data is as it was, but {} did not start again.", down.join(" and ")),
                    still_runs: false,
                },
                service_status: Some("failed".into()),
                changed: None,
            });
        }
        if self.moves {
            return Ok(self.stays(reason));
        }
        let left = match self.stopped.is_empty() {
            true => deploys::left_by_the_last(self.deployment).await?,
            false => Left::Running,
        };

        Ok(Ending {
            end: End::Failed {
                reason,
                left: match self.stopped.is_empty() {
                    true => left.words().to_owned(),
                    false => "What was stopped runs again.".to_owned(),
                },
                still_runs: left == Left::Running,
            },
            service_status: None,
            changed: Some(false),
        })
    }

    /// Ends a restore on another machine that failed: the service never got there.
    fn stays(&self, reason: String) -> Ending {
        Ending {
            end: End::Failed {
                reason,
                left: "The service stays on its machine.".to_owned(),
                still_runs: false,
            },
            service_status: None,
            changed: Some(false),
        }
    }
}

/// Whether the service's last restore may have left unpacked files in its volumes: it was cut off, or
/// its machine went away. One that succeeded can leave the files from before it, which only the volumes
/// tell (`Containers::holds_leftovers`).
pub(crate) async fn left_something(service_id: u64) -> laravel::Result<bool> {
    let last = Deployment::query()
        .filter(Deployment::service_id.eq(service_id))
        .filter(Deployment::action.eq("restore"))
        .order_by(Deployment::id.desc())
        .first()
        .await?;

    Ok(last.is_some_and(|last| last.status == "failed"))
}

/// Reads an archive to its end, which has to be as large as it was when it was made.
fn whole(path: &Path, size: Option<u64>) -> Result<u64, String> {
    let found = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if let Some(size) = size.filter(|size| *size != found) {
        return Err(format!("The archive is {found} bytes large and was made with {size}."));
    }

    archive::check(path)
        .map(|contents| contents.bytes)
        .map_err(|error| error.to_string())
}

async fn download_from(
    destination: &S3Destination,
    backup: &Backup,
    volumes: &[String],
    workdir: &Path,
) -> Result<u64, String> {
    let bucket = destination.client().map_err(|e| e.to_string())?;
    let mut total = 0;

    for volume in volumes {
        total += bucket
            .download(&backup.key(volume), &archive_path(workdir, volume))
            .await
            .map_err(|e| e.to_string())?;
    }

    Ok(total)
}

/// What a restore of a whole server did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ServerRestore {
    pub started: usize,
    /// The services whose newest backup doesn't fit them. Somebody has to look at those.
    pub left_out: Vec<String>,
}

/// Restores the newest good backup of every service on `server`, for a machine that was
/// replaced: the server row keeps its WireGuard address and only its real address changed.
pub async fn restore_server(server: &Server, hub: &Hub) -> laravel::Result<ServerRestore> {
    let services = Service::query().filter(Service::server_id.eq(server.id)).get().await?;
    let mut done = ServerRestore::default();

    for service in services {
        let Some(backup) = Backup::latest_restorable(service.id).await? else {
            continue;
        };
        let comparison = backup_compare::with_service(&backup, &service).await?;
        if comparison.is_err() || comparison.is_ok_and(|comparison| comparison.level == Level::Major) {
            done.left_out.push(service.name);
            continue;
        }
        let gives_up = Some("Given up: its machine was replaced and restored from backups.");
        let restore = begin(&service, &backup, Some(server.id), gives_up, Level::Slight, hub.clone()).await?;
        done.started += usize::from(restore.is_some());
    }

    for mut database in Database::query()
        .filter(Database::server_id.eq(server.id))
        .get()
        .await?
    {
        if !database.is_managed() || database_backups::busy(&database).await? {
            continue;
        }
        if let Some(backup) = DatabaseBackup::latest_restorable(database.id).await?
            && database_backups::restore(&mut database, &backup, hub.clone()).await?
        {
            done.started += 1;
        }
    }

    Ok(done)
}

#[cfg(test)]
mod tests {
    use laravel::model::create;
    use laravel::testing::prelude::*;

    use super::*;
    use crate::models::Project;

    /// What it ran before the hub noted where says nothing about the machine it comes to.
    #[laravel::test(app = crate::testing::create)]
    async fn a_service_that_moves_brings_no_port_it_is_only_presumed_to_have(_app: Application) -> laravel::Result<()> {
        let project = create!(Project { name: "Lab" }).await?;
        let nas = create!(Server {
            name: "nas",
            host: "nas.test",
            username: "podman",
            public_key: "ssh-ed25519 test",
            wg_address: Some("10.213.7.3"),
        })
        .await?;
        let on_port = |port: u16| format!("services: {{web: {{image: x, ports: ['{port}:80']}}}}");
        let service = async |name: &str, server_id: Option<u64>, port: u16| {
            create!(Service {
                project: &project,
                server_id,
                name,
                app_name: Service::app_name_for(name),
                compose: on_port(port),
            })
            .await
        };
        let notes = service("Notes", Some(nas.id), 8080).await?;
        let mut blog = service("Blog", None, 8081).await?;
        create!(Deployment {
            service: &blog,
            action: "deploy",
            status: "succeeded",
            presumed_compose: Some(on_port(8080)),
        })
        .await?;
        let refusals = async || proxy_ports::refusals(&notes, &notes.stack()?).await;

        let mut restore = deploys::record_queued(&blog, "restore", Trigger::Manual).await?;
        assert!(move_to(&mut blog, Some(nas.id), &restore, None).await?);
        assert!(deploys::end(&mut restore, Ok(()), String::new()).await?);
        assert_eq!(refusals().await?, Vec::<String>::new());
        create!(Deployment {
            service: &blog,
            server_id: Some(nas.id),
            action: "deploy",
            status: "failed",
            compose: Some(on_port(8081)),
        })
        .await?;
        assert_eq!(refusals().await?, Vec::<String>::new());

        Ok(())
    }

    /// The hub was paused, say, and another of its processes took the restore for dead.
    #[laravel::test(app = crate::testing::create)]
    async fn a_restore_that_was_given_up_moves_nothing(_app: Application) -> laravel::Result<()> {
        let project = create!(Project { name: "Lab" }).await?;
        let nas = create!(Server {
            name: "nas",
            host: "nas.test",
            username: "podman",
            public_key: "ssh-ed25519 test",
        })
        .await?;
        for is_lost in [true, false] {
            let mut service = create!(Service {
                project: &project,
                name: "Wiki",
                app_name: Service::app_name_for("Wiki"),
                compose: "services: {}",
            })
            .await?;
            let held = json!({ "phase": "switch", "status": "running", "since": "2026-12-28T03:00:00Z" });
            let stuck = create!(Deployment {
                service: &service,
                action: "deploy",
                status: "running",
                held: Some(held.to_string()),
            })
            .await?;
            let restore = deploys::record_queued(&service, "restore", Trigger::Manual).await?;
            if is_lost {
                assert!(deploys::give_up(restore.clone()).await?);
            }

            let moved = move_to(&mut service, Some(nas.id), &restore, Some("Given up.")).await?;

            assert_eq!(moved, !is_lost);
            assert_eq!(service.server_id, (!is_lost).then_some(nas.id));
            let stuck = Deployment::find_or_fail(stuck.id).await?;
            assert_eq!(stuck.held.is_some(), is_lost);
            assert_eq!(stuck.status, if is_lost { "running" } else { "failed" });
        }

        Ok(())
    }
}
