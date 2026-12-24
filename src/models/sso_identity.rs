use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{SsoProvider, User};

/// A hub account's link to one person at a provider. Sign-in finds the account by provider and
/// subject alone; the email is only there to show which login was linked.
#[model(route_key = "uuid", hooks)]
pub struct SsoIdentity {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    #[serde(skip)]
    pub user_id: u64,
    #[serde(skip)]
    pub sso_provider_id: u64,
    #[serde(skip)]
    pub subject: String,
    /// As the provider last reported it. Never used to find an account.
    pub email: Option<String>,
    pub linked_at: Timestamp,
    pub last_used_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub sso_provider: BelongsTo<SsoProvider>,
}

impl SsoIdentity {
    /// Whether one of these accounts can sign in through the provider password logins are off for.
    pub async fn opens_for_any(accounts: &[u64]) -> laravel::Result<bool> {
        let required = SsoProvider::query()
            .filter(!SsoProvider::required_since.is_null())
            .pluck(SsoProvider::id)
            .await?;
        let linked = Self::query()
            .filter(Self::sso_provider_id.is_in(required))
            .pluck(Self::user_id)
            .await?;

        Ok(linked.iter().any(|id| accounts.contains(id)))
    }

    /// The link for exactly this subject. MariaDB compares text without regard to case or
    /// trailing spaces, but two subjects that differ in either are two people...
    pub async fn of_subject(provider: &SsoProvider, subject: &str) -> laravel::Result<Option<Self>> {
        let found = Self::query()
            .filter(Self::sso_provider_id.eq(provider.id))
            .filter(Self::subject.eq(subject))
            .first()
            .await?;

        Ok(found.filter(|identity| identity.subject == subject))
    }
}

crate::models::public_id!(SsoIdentity);
