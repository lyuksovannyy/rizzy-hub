use laravel::model::model;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::support::operations;

/// How far one thing got in signing in through Authentik: the hub itself, an app or a guarded
/// domain. Only `support::sso_wiring` writes it. The connection itself is kept elsewhere (the
/// service's and the domain's `authentik_id`, the sign-in provider), so a row alone proves nothing.
#[model(route_key = "uuid", hooks)]
pub struct SsoWiring {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    /// `panel`, `app:<service>` or `guard:<domain>`, by UUID. Unique, so one thing is never wired
    /// twice at once.
    pub target: String,
    #[serde(skip)]
    pub authentik_id: u64,
    #[serde(skip)]
    pub service_id: Option<u64>,
    #[serde(skip)]
    pub service_domain_id: Option<u64>,
    /// The hub's own sign-in provider made for the panel.
    #[serde(skip)]
    pub sso_provider_id: Option<u64>,
    pub state: WiringState,
    /// The group in Authentik whose members may sign in to it, and Authentik's id of that group.
    pub group_name: Option<String>,
    pub group_uuid: Option<String>,
    /// Only members of a group may sign in to it, or are to once Authentik knows it. `false` for what
    /// was connected before the hub made groups, until somebody wires it again.
    #[default]
    #[serde(skip)]
    pub limited: bool,
    /// The addresses the panel was wired with; others mean it has to be wired again.
    #[serde(skip)]
    pub address: Option<String>,
    /// Why it failed, or what is left to do although it is wired. A guard that failed without one
    /// is in Authentik, and wired once its proxy asks for the sign-in.
    pub problem: Option<String>,
    pub wired_at: Option<Timestamp>,
    /// The run that has it. Without one, a `Wiring` row waits for the app's own deploy.
    #[serde(skip)]
    pub runner: Option<String>,
    #[serde(skip)]
    pub heartbeat_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum WiringState {
    Queued,
    Wiring,
    Wired,
    Failed,
    /// Someone disconnected it. Only asking for it wires it again.
    Off,
}

impl SsoWiring {
    pub async fn of(target: &str) -> laravel::Result<Option<Self>> {
        Self::query().filter(Self::target.eq(target)).first().await
    }

    fn is_claimed(&self) -> bool {
        matches!(self.state, WiringState::Queued | WiringState::Wiring) && self.runner.is_some()
    }

    /// Whether a run has it right now.
    pub fn is_running(&self) -> bool {
        self.is_claimed() && !self.is_cut_off()
    }

    /// Whether the run that had it died before it was done.
    pub fn is_cut_off(&self) -> bool {
        self.is_claimed() && operations::is_cut_off(self.runner.as_deref(), self.heartbeat_at, self.updated_at)
    }
}

crate::models::public_id!(SsoWiring);
