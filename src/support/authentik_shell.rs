//! What the hub does inside an Authentik container. Everything that touches Authentik goes
//! through this one trait, so tests can stand in for it and the setup's rules can be checked
//! without an Authentik.

use std::net::SocketAddrV4;
use std::pin::Pin;
use std::time::Duration;

use hub_ops::outpost::{self, Kind};
use laravel::container::{Inject, singleton};
use laravel::str::Uuid;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::models::{PendingAdmin, Service, User};
use crate::support::{deploys, proxies};

/// How long a freshly started Authentik or Forgejo may take to answer.
const READY_TIMEOUT: Duration = Duration::from_secs(6 * 60);
const READY_POLL: Duration = Duration::from_secs(10);

/// Marks failures the hub's own script reports, which retrying won't fix.
pub const REFUSED: &str = "rizzy-hub:";

/// The Authentik group whose members are superusers there, and admins in the apps.
pub const ADMINS: &str = "authentik Admins";

/// `Err` says in words why Authentik couldn't be asked or didn't do it.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// Whether this is still the Authentik whose admin the hub proved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identity {
    Same,
    /// Another database, or the admin is gone, deactivated or no admin any more; the reason, in
    /// words.
    Different(String),
}

/// Whether a setup was ever completed in this Authentik. It keeps that itself, so a hub restored
/// from an older backup finds out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Completion {
    #[default]
    Never,
    /// By this hub, and the admin made then still is one.
    By(ProvenAdmin),
    /// The admin made then is gone, no admin any more or not this hub's.
    Lost,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProvenAdmin {
    pub uuid: String,
    pub username: String,
    /// The hub account that typed it, by UUID. `None` for one made before the hub wrote that down.
    #[serde(default)]
    pub made_by: Option<String>,
}

pub trait AuthentikShell: Send + Sync {
    /// Waits until Authentik's first start is over and people could sign in.
    fn started<'a>(&'a self, hub: &'a Hub, authentik: &'a Service) -> Answer<'a, ()>;

    /// Whether nobody but akadmin, Authentik's own service accounts and an admin carrying
    /// `nonce` exists: its setup never ended. Asks once, without waiting.
    fn is_pristine<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, nonce: &'a str) -> Answer<'a, bool>;

    /// Whether a setup was completed in it before, by the hub that marks its admin with `nonce`.
    /// Asks once, without waiting, and changes nothing.
    fn completed<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, nonce: &'a str) -> Answer<'a, Completion>;

    /// Creates the admin, marked with `nonce` and the hub account that typed it, or goes on with one a cut-off attempt left.
    /// Fails, never adopts, when the username is anyone else's, and checks that Authentik is
    /// pristine in the same transaction. An `attempt` older than the one that made the admin
    /// is refused: it was given up, but may still be trying. So is every attempt once a setup
    /// was completed.
    fn create_admin<'a>(
        &'a self,
        hub: &'a Hub,
        authentik: &'a Service,
        admin: &'a PendingAdmin,
        nonce: &'a str,
        attempt: Uuid,
    ) -> Answer<'a, ()>;

    /// Reads the admin back: active, a superuser, its password right and marked with `nonce`.
    /// Answers with Authentik's id of it.
    fn verify_admin<'a>(
        &'a self,
        hub: &'a Hub,
        authentik: &'a Service,
        admin: &'a PendingAdmin,
        nonce: &'a str,
    ) -> Answer<'a, String>;

    /// Completes the setup for good: deactivates akadmin and takes its password, sessions and
    /// bootstrap token, once the admin proven as `admin_uuid` can take over.
    fn retire_akadmin<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, admin_uuid: &'a str) -> Answer<'a, ()>;

    /// Whether the admin proven as `admin_uuid` is still this Authentik's admin. The id is random
    /// and Authentik's own, so another database never has it. Asks once, without waiting.
    fn identify<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, admin_uuid: &'a str) -> Answer<'a, Identity>;

    /// Where `service`, an Authentik or a standalone outpost as it is deployed now, answers the
    /// proxies: an address of its machine in the WireGuard network. `None` when anything else, or
    /// nothing, is in its place. Asks once, without waiting.
    fn outpost<'a>(&'a self, hub: &'a Hub, service: &'a Service, kind: Kind) -> Answer<'a, Option<SocketAddrV4>>;

    /// Runs `apply.py`, which puts something into Authentik or takes it out. Answers with
    /// Authentik's id of the group that may sign in to what was put in.
    fn apply<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, script: &'a str) -> Answer<'a, Option<String>>;

    /// Which of `hostnames` that outpost asks for a sign-in already. Asks once, without waiting.
    fn guarded<'a>(
        &'a self,
        hub: &'a Hub,
        service: &'a Service,
        kind: Kind,
        hostnames: &'a [String],
    ) -> Answer<'a, Vec<String>>;

    /// Whether a standalone outpost answers. `Err` when its machine doesn't. Asks once, without
    /// waiting.
    fn answers<'a>(&'a self, hub: &'a Hub, outpost: &'a Service) -> Answer<'a, bool>;

    /// Runs `outposts.py`, made with `script`, and answers with the token it was asked for.
    fn keep_outposts<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, script: &'a str)
    -> Answer<'a, Option<String>>;

    /// Runs one of the hub's own Python scripts, made with `script`.
    fn run<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, script: &'a str) -> Answer<'a, ()>;
}

/// The hub's script `source` with its arguments, as `ak shell` runs it.
pub fn script(source: &str, arguments: &Value) -> String {
    // Python reads a JSON string as the same string, so nothing in it can end the literal.
    let quoted = |value: &str| serde_json::to_string(value).expect("strings always serialize");
    format!(
        "import json\nREFUSED = {}\nARGS = json.loads({})\n{COMMON}\n{source}",
        quoted(REFUSED),
        quoted(&arguments.to_string()),
    )
}

/// The container of Authentik's web server.
pub fn web_container(authentik: &Service) -> String {
    outpost_container(authentik, Kind::Embedded)
}

/// The container of `service` that answers the proxies.
pub fn outpost_container(service: &Service, kind: Kind) -> String {
    format!("{}-{}", service.app_name, kind.compose_service())
}

/// The shell of the running application.
pub async fn shell() -> Result<Inject<dyn AuthentikShell>, String> {
    laravel::resolve::<dyn AuthentikShell>()
        .await
        .map_err(|error| error.to_string())
}

/// `ak shell` in Authentik's server container.
pub struct AkShell;

#[singleton(as = dyn AuthentikShell)]
async fn ak_shell() -> laravel::Result<AkShell> {
    Ok(AkShell)
}

const COMMON: &str = include_str!("../../resources/authentik/common.py");
const STARTED: &str = include_str!("../../resources/authentik/started.py");
const PRISTINE: &str = include_str!("../../resources/authentik/pristine.py");
const COMPLETED: &str = include_str!("../../resources/authentik/completed.py");
const CREATE_ADMIN: &str = include_str!("../../resources/authentik/create_admin.py");
const VERIFY_ADMIN: &str = include_str!("../../resources/authentik/verify_admin.py");
const RETIRE_AKADMIN: &str = include_str!("../../resources/authentik/retire_akadmin.py");
const IDENTIFY: &str = include_str!("../../resources/authentik/identify.py");

/// Reads the script from stdin: arguments of a command show in every process list, and `ak
/// shell` alone gives up on a stdin that is slow to arrive.
const LOADER: &str = "import sys; exec(sys.stdin.buffer.read(), {})";

/// What `answer` in `common.py` puts before an answer, to tell it from Authentik's logs.
const ANSWER: &str = "rizzy-hub-answer ";

impl AkShell {
    /// Runs a script once and returns what it printed.
    async fn python(&self, hub: &Hub, authentik: &Service, script: &str) -> Result<String, String> {
        let containers = deploys::containers(authentik, hub).await.map_err(|e| e.to_string())?;

        containers
            .exec_with_input(&web_container(authentik), None, &["ak", "shell", "-c", LOADER], script)
            .await
            .map_err(|error| reason(&error.to_string()))
    }

    async fn ask<T: DeserializeOwned>(&self, hub: &Hub, authentik: &Service, script: &str) -> Result<T, String> {
        let printed = self.python(hub, authentik, script).await?;

        printed
            .lines()
            .find_map(|line| line.strip_prefix(ANSWER))
            .and_then(|answer| serde_json::from_str(answer).ok())
            .ok_or_else(|| format!("{REFUSED} Authentik gave no answer."))
    }
}

/// The last line of a failed command says what went wrong; the rest is Authentik's logs.
fn reason(error: &str) -> String {
    error
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or(error)
        .to_owned()
}

fn plain(error: String) -> String {
    match error.split_once(REFUSED) {
        Some((_, reason)) => reason.trim().to_owned(),
        None => error,
    }
}

/// A failed command as one line a page can show.
pub fn in_a_line(error: &str) -> String {
    plain(reason(error))
}

impl AuthentikShell for AkShell {
    fn started<'a>(&'a self, hub: &'a Hub, authentik: &'a Service) -> Answer<'a, ()> {
        Box::pin(async move { self.run(hub, authentik, &script(STARTED, &json!({}))).await })
    }

    fn is_pristine<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, nonce: &'a str) -> Answer<'a, bool> {
        Box::pin(async move {
            self.ask(hub, authentik, &script(PRISTINE, &json!({ "nonce": nonce })))
                .await
                .map_err(plain)
        })
    }

    fn completed<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, nonce: &'a str) -> Answer<'a, Completion> {
        #[derive(Deserialize)]
        struct Completed {
            completed: bool,
            admin: Option<ProvenAdmin>,
        }

        Box::pin(async move {
            let found: Completed = self
                .ask(hub, authentik, &script(COMPLETED, &json!({ "nonce": nonce })))
                .await
                .map_err(plain)?;

            Ok(match found {
                Completed { completed: false, .. } => Completion::Never,
                Completed { admin: Some(admin), .. } => Completion::By(admin),
                Completed { admin: None, .. } => Completion::Lost,
            })
        })
    }

    fn create_admin<'a>(
        &'a self,
        hub: &'a Hub,
        authentik: &'a Service,
        admin: &'a PendingAdmin,
        nonce: &'a str,
        attempt: Uuid,
    ) -> Answer<'a, ()> {
        Box::pin(async move {
            let made_by = match admin.user_id {
                Some(id) => User::find(id).await.map_err(|e| e.to_string())?,
                None => None,
            };
            let arguments = json!({
                "nonce": nonce,
                "attempt": attempt.to_string(),
                "made_by": made_by.map(|user| user.uuid.to_string()),
                "username": admin.username,
                "name": admin.name,
                "email": admin.email,
                "password": admin.password,
                "group": ADMINS,
            });
            self.run(hub, authentik, &script(CREATE_ADMIN, &arguments)).await
        })
    }

    fn verify_admin<'a>(
        &'a self,
        hub: &'a Hub,
        authentik: &'a Service,
        admin: &'a PendingAdmin,
        nonce: &'a str,
    ) -> Answer<'a, String> {
        let arguments = json!({ "nonce": nonce, "username": admin.username, "password": admin.password });
        Box::pin(async move {
            let script = script(VERIFY_ADMIN, &arguments);
            retry(|| self.ask(hub, authentik, &script)).await
        })
    }

    fn retire_akadmin<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, admin_uuid: &'a str) -> Answer<'a, ()> {
        Box::pin(async move {
            self.run(hub, authentik, &script(RETIRE_AKADMIN, &json!({ "admin": admin_uuid })))
                .await
        })
    }

    fn identify<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, admin_uuid: &'a str) -> Answer<'a, Identity> {
        Box::pin(async move {
            let script = script(IDENTIFY, &json!({ "admin": admin_uuid }));
            let difference: Option<String> = self.ask(hub, authentik, &script).await.map_err(plain)?;

            Ok(difference.map_or(Identity::Same, Identity::Different))
        })
    }

    fn outpost<'a>(&'a self, hub: &'a Hub, service: &'a Service, kind: Kind) -> Answer<'a, Option<SocketAddrV4>> {
        Box::pin(async move {
            let Some(machine) = proxies::upstream(service).await.map_err(|e| e.to_string())? else {
                return Ok(None);
            };
            let containers = deploys::containers(service, hub).await.map_err(|e| e.to_string())?;
            let inspected = containers
                .inspect(&outpost_container(service, kind))
                .await
                .map_err(|e| e.to_string())?;

            Ok(inspected.and_then(|inspected| outpost::address(kind, &inspected, machine)))
        })
    }

    fn apply<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, script: &'a str) -> Answer<'a, Option<String>> {
        Box::pin(async move { retry(|| self.ask(hub, authentik, script)).await })
    }

    fn guarded<'a>(
        &'a self,
        hub: &'a Hub,
        service: &'a Service,
        kind: Kind,
        hostnames: &'a [String],
    ) -> Answer<'a, Vec<String>> {
        Box::pin(async move {
            let containers = deploys::containers(service, hub).await.map_err(|e| e.to_string())?;

            outpost::guarded(&containers, &outpost_container(service, kind), hostnames)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn answers<'a>(&'a self, hub: &'a Hub, outpost: &'a Service) -> Answer<'a, bool> {
        Box::pin(async move {
            let containers = deploys::containers(outpost, hub).await.map_err(|e| e.to_string())?;
            let container = outpost_container(outpost, Kind::Standalone);
            let inspected = containers.inspect(&container).await.map_err(|e| e.to_string())?;
            // Nothing can be run in a container that is gone or stopped.
            if !inspected.is_some_and(|inspected| inspected["State"]["Running"].as_bool() == Some(true)) {
                return Ok(false);
            }

            outpost::answers(&containers, &container)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn keep_outposts<'a>(
        &'a self,
        hub: &'a Hub,
        authentik: &'a Service,
        script: &'a str,
    ) -> Answer<'a, Option<String>> {
        Box::pin(async move { retry(|| self.ask(hub, authentik, script)).await })
    }

    fn run<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, script: &'a str) -> Answer<'a, ()> {
        Box::pin(async move { retry(|| self.python(hub, authentik, script)).await.map(drop) })
    }
}

/// Tries again while the app is still starting.
pub async fn retry<F, Fut, T>(mut attempt: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
    loop {
        match attempt().await {
            Ok(value) => return Ok(value),
            Err(error) if error.contains(REFUSED) || tokio::time::Instant::now() >= deadline => {
                return Err(in_a_line(&error));
            }
            Err(_) => tokio::time::sleep(READY_POLL).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_stay_one_string_in_the_script() {
        let script = script("answer(1)", &json!({ "password": "a\"b'c\\\n)\nimport os" }));

        let line = script
            .lines()
            .find(|line| line.starts_with("ARGS = "))
            .expect("arguments");
        let literal = line
            .strip_prefix("ARGS = json.loads(")
            .and_then(|rest| rest.strip_suffix(')'))
            .expect("one call");
        let arguments: String = serde_json::from_str(literal).expect("one string");
        let arguments: Value = serde_json::from_str(&arguments).expect("JSON");
        assert_eq!(arguments["password"], "a\"b'c\\\n)\nimport os");
        assert!(!script.lines().any(|line| line.starts_with("import os")));
        assert!(script.ends_with("answer(1)"));
    }

    #[test]
    fn a_refusal_is_told_apart_from_the_logs_around_it() {
        let error =
            "podman failed: {\"event\": \"Task enqueued\"}\nrizzy-hub: The username egor is taken in Authentik.\n";

        assert!(reason(error).contains(REFUSED));
        assert_eq!(plain(reason(error)), "The username egor is taken in Authentik.");
    }
}
