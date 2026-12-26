use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::{Server, Service};

/// An outpost of the hub's Authentik on one server, whose proxy asks it instead of Authentik
/// itself. It is an ordinary service; this says whose outpost it is and how it does. In
/// Authentik it has the same `uuid`.
#[model(route_key = "uuid", hooks)]
pub struct Outpost {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    #[serde(skip)]
    pub service_id: u64,
    /// The machine it is on, which for the hub's own is its row as a server. Unique.
    #[serde(skip)]
    pub server_id: u64,
    /// The Authentik it asks.
    #[serde(skip)]
    pub authentik_id: u64,
    pub state: OutpostState,
    /// Of the image it was last deployed with.
    pub version: Option<String>,
    /// Where it was last seen answering the proxies. Only `support::guards` writes this, and the
    /// revision with it.
    #[serde(skip)]
    pub address: Option<String>,
    #[default]
    #[serde(skip)]
    pub address_revision: i64,
    /// It is about to be stopped by hand: until then it doesn't count, even if it is seen.
    #[serde(skip)]
    pub leaves_until: Option<Timestamp>,
    pub answered_at: Option<Timestamp>,
    /// Looks in a row it didn't answer.
    #[default]
    #[serde(skip)]
    pub misses: i64,
    /// Set once somebody was told that it doesn't answer.
    #[serde(skip)]
    pub alerted_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub service: BelongsTo<Service>,
    #[belongs_to]
    pub server: BelongsTo<Server>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum OutpostState {
    /// It never answered yet, so nothing asks it.
    Installing,
    Running,
    /// It answered before. What it guards stays closed until it does again.
    Unreachable,
    /// What it guards goes back to Authentik itself.
    Removing,
}

impl Outpost {
    /// The outpost a service is, if it is one.
    pub async fn find_for(service: &Service) -> laravel::Result<Option<Self>> {
        Self::query().filter(Self::service_id.eq(service.id)).first().await
    }

    /// The outposts of an Authentik, oldest first.
    pub async fn of(authentik: &Service) -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(Self::authentik_id.eq(authentik.id))
            .order_by(Self::id.asc())
            .get()
            .await
    }

    /// What it is while it doesn't answer, or after its removal failed. One that never answered
    /// isn't in use.
    pub fn when_silent(&self) -> OutpostState {
        match self.answered_at {
            Some(_) => OutpostState::Unreachable,
            None => OutpostState::Installing,
        }
    }

    /// Whether the proxy on its server is to ask it.
    pub fn is_in_use(&self) -> bool {
        matches!(self.state, OutpostState::Running | OutpostState::Unreachable)
    }
}

crate::models::public_id!(Outpost);

/// An outpost that is gone from the hub and still has to be deleted in its Authentik, where its
/// token works until then. `outpost_uuid` is what it is called there.
#[model]
pub struct OutpostRemoval {
    pub id: u64,
    pub outpost_uuid: Uuid,
    pub authentik_id: u64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
