use laravel::crypt::Encrypted;
use laravel::db;
use laravel::model::{BelongsTo, create, model};
use laravel::prelude::*;
use laravel::str::{Uuid, random, uuid7};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::Service;

/// How far the hub's setup of one Authentik got. Only `support::authentik_setup` moves it, and
/// only a setup in `Ready` lets anything be connected to that Authentik.
#[model(route_key = "uuid", hooks)]
pub struct AuthentikSetup {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    #[serde(skip)]
    pub service_id: u64,
    /// One run of the setup. A run that was given up can't write over a later one, here or in
    /// Authentik, which is why these ids have to sort by time.
    #[serde(skip)]
    pub attempt: Uuid,
    pub state: SetupState,
    /// Marks the admin the hub made inside Authentik. It outlives an attempt, so an admin made
    /// just before the hub lost track is recognised when the setup is finished later.
    #[serde(skip)]
    pub nonce: String,
    /// The hub account that made the admin, so the admin is that person. `None` when the hub can't
    /// tell.
    #[serde(skip)]
    pub user_id: Option<u64>,
    /// It just got ready, and nothing was connected yet. Only `support::sso_wiring` clears it.
    #[default]
    #[serde(skip)]
    pub wiring_due: bool,
    /// Kept only until the admin is proven or the attempt fails.
    #[serde(skip)]
    pub pending_admin: Option<Encrypted<PendingAdmin>>,
    /// Authentik's own id of the admin, as read back from it.
    pub admin_uuid: Option<String>,
    pub admin_username: Option<String>,
    pub verified_at: Option<Timestamp>,
    /// Why it is incomplete or suspended.
    pub failure: Option<String>,
    /// The hub process creating or checking the admin, and its last sign of life.
    #[serde(skip)]
    pub runner: Option<String>,
    #[serde(skip)]
    pub heartbeat_at: Option<Timestamp>,
    /// Where its web server was last seen answering the proxies. Only `support::guards` writes
    /// this, and the revision with it.
    #[serde(skip)]
    pub outpost: Option<String>,
    #[default]
    #[serde(skip)]
    pub outpost_revision: i64,
    /// Its web server is about to be stopped or removed by hand: until then it doesn't count,
    /// even if it is seen.
    #[serde(skip)]
    pub outpost_leaves_until: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub service: BelongsTo<Service>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum SetupState {
    /// Authentik's first deploy is under way.
    Installing,
    CreatingAdmin,
    Verifying,
    /// The hub made the admin and read it back. The only state that lets anything connect.
    Ready,
    /// The setup never got that far, or the hub didn't run it.
    Incomplete,
    /// It was ready, but its proven admin is gone or no longer an admin.
    Suspended,
}

/// The admin typed on the Single sign-on page.
#[derive(Clone, Serialize, Deserialize, db::Json)]
pub struct PendingAdmin {
    pub username: String,
    pub name: String,
    pub email: String,
    pub password: String,
    /// The hub account that typed it.
    #[serde(default)]
    pub user_id: Option<u64>,
}

impl std::fmt::Debug for PendingAdmin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingAdmin")
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

impl AuthentikSetup {
    /// The setup of an Authentik service. One the hub has no record of was written by hand, so
    /// it is incomplete from the start.
    pub async fn of(authentik: &Service) -> laravel::Result<Self> {
        if let Some(setup) = Self::find_for(authentik).await? {
            return Ok(setup);
        }
        let created = create!(AuthentikSetup {
            service: authentik,
            attempt: uuid7(),
            state: SetupState::Incomplete,
            nonce: random(40),
            failure: Some("It was not installed from the Single sign-on page."),
        })
        .await;

        match created {
            Err(error) if db::is_unique_violation(&error) => Ok(Self::query()
                .filter(Self::service_id.eq(authentik.id))
                .first_or_fail()
                .await?),
            created => created,
        }
    }

    pub async fn find_for(authentik: &Service) -> laravel::Result<Option<Self>> {
        Self::query().filter(Self::service_id.eq(authentik.id)).first().await
    }
}

crate::models::public_id!(AuthentikSetup);
