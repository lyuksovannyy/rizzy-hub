//! What the hub does inside an Authentik container. Everything that touches Authentik goes
//! through this one trait, so tests can stand in for it and the setup's rules can be checked
//! without an Authentik.

use std::pin::Pin;
use std::time::Duration;

use laravel::container::{Inject, singleton};

use crate::config::hub::Hub;
use crate::models::{PendingAdmin, Service};
use crate::support::deploys;

/// How long a freshly started Authentik or Forgejo may take to answer.
const READY_TIMEOUT: Duration = Duration::from_secs(6 * 60);
const READY_POLL: Duration = Duration::from_secs(10);

/// Marks failures the hub's own script reports, which retrying won't fix.
pub const REFUSED: &str = "rizzy-hub:";

/// `Err` says in words why Authentik couldn't be asked or didn't do it.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// Whether this is still the Authentik whose admin the hub proved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identity {
    Same,
    /// Another database, or the admin is gone; the reason, in words.
    Different(String),
}

pub trait AuthentikShell: Send + Sync {
    /// Whether nobody but akadmin, Authentik's own service accounts and an admin carrying
    /// `nonce` exists: its setup never ended.
    fn is_pristine<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, nonce: &'a str) -> Answer<'a, bool>;

    /// Creates the admin, marked with `nonce`. Must fail, not adopt, when the username is taken
    /// by anyone without that mark, and must check that Authentik is pristine in the same
    /// transaction.
    fn create_admin<'a>(
        &'a self,
        hub: &'a Hub,
        authentik: &'a Service,
        admin: &'a PendingAdmin,
        nonce: &'a str,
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

    /// Whether the admin proven as `admin_uuid`, with `nonce`, is still in this Authentik.
    fn identify<'a>(
        &'a self,
        hub: &'a Hub,
        authentik: &'a Service,
        admin_uuid: &'a str,
        nonce: &'a str,
    ) -> Answer<'a, Identity>;

    /// Runs one of the hub's own Python scripts.
    fn run<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, script: &'a str) -> Answer<'a, ()>;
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

/// Until the hub can prove an admin against a real Authentik it says so, and no setup becomes
/// ready.
const UNPROVEN: &str = "This version of the hub can't check Authentik's accounts yet.";

impl AuthentikShell for AkShell {
    fn is_pristine<'a>(&'a self, _: &'a Hub, _: &'a Service, _: &'a str) -> Answer<'a, bool> {
        Box::pin(async { Err(UNPROVEN.into()) })
    }

    fn create_admin<'a>(&'a self, _: &'a Hub, _: &'a Service, _: &'a PendingAdmin, _: &'a str) -> Answer<'a, ()> {
        Box::pin(async { Err(UNPROVEN.into()) })
    }

    fn verify_admin<'a>(&'a self, _: &'a Hub, _: &'a Service, _: &'a PendingAdmin, _: &'a str) -> Answer<'a, String> {
        Box::pin(async { Err(UNPROVEN.into()) })
    }

    fn identify<'a>(&'a self, _: &'a Hub, _: &'a Service, _: &'a str, _: &'a str) -> Answer<'a, Identity> {
        Box::pin(async { Err(UNPROVEN.into()) })
    }

    fn run<'a>(&'a self, hub: &'a Hub, authentik: &'a Service, script: &'a str) -> Answer<'a, ()> {
        Box::pin(async move {
            let containers = deploys::containers(authentik, hub).await.map_err(|e| e.to_string())?;
            let container = authentik.stack().map_err(|e| e.to_string())?.container_name("server");

            let (containers, container) = (&containers, container.as_str());
            retry(|| async move {
                containers
                    .exec_in(container, &["ak", "shell", "-c", script])
                    .await
                    .map(drop)
                    .map_err(|e| e.to_string())
            })
            .await
        })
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
                return Err(error.lines().last().unwrap_or(&error).trim().to_owned());
            }
            Err(_) => tokio::time::sleep(READY_POLL).await,
        }
    }
}
