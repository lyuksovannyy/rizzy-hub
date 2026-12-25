use laravel::model::{BelongsTo, HasMany, model};
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};

use crate::models::NotificationChannel;
use crate::support::notifications::Kind;

/// Something the hub told its people. Every account sees the same ones and has its own mark of
/// how far it has read (`User::notifications_read`).
#[model(route_key = "uuid", hooks)]
pub struct Notification {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub kind: Kind,
    /// In the panel's one status vocabulary (`ui/Status`): `failed`, `partial`, `unreachable`...
    pub status: String,
    pub title: String,
    pub body: Option<String>,
    /// The hub's page about it.
    pub path: Option<String>,
    pub created_at: Timestamp,

    #[has_many]
    pub deliveries: HasMany<NotificationDelivery>,
}

crate::models::public_id!(Notification);

impl Notification {
    pub const KEPT_DAYS: i64 = 90;
    /// A hub whose servers come and go for weeks must not fill the page it is read on.
    const KEPT_MOST: u64 = 500;

    pub async fn prune() -> laravel::Result<()> {
        let expired = laravel::now().timestamp() - (Self::KEPT_DAYS * 24).hours();
        Self::query().filter(Self::created_at.lt(expired)).delete().await?;

        let oldest_kept = Self::query()
            .order_by(Self::id.desc())
            .limit(Self::KEPT_MOST)
            .get()
            .await?
            .pop();
        if let Some(oldest_kept) = oldest_kept {
            Self::query().filter(Self::id.lt(oldest_kept.id)).delete().await?;
        }

        Ok(())
    }
}

/// One notification on its way to one channel. Kept until it arrives, so an alert about a broken
/// network still gets out once the network is back.
#[model]
pub struct NotificationDelivery {
    #[serde(skip)]
    pub id: u64,
    #[serde(skip)]
    pub notification_id: u64,
    #[serde(skip)]
    pub notification_channel_id: u64,
    #[default]
    pub attempts: i64,
    pub sent_at: Option<Timestamp>,
    pub error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub notification: BelongsTo<Notification>,
    #[belongs_to]
    pub notification_channel: BelongsTo<NotificationChannel>,
}
