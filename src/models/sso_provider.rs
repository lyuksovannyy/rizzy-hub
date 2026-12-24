use laravel::crypt::Encrypted;
use laravel::db::{self, col};
use laravel::model::{model, update};
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};

use crate::support::oidc::{self, Discovery};

/// An OpenID Connect provider that hub accounts can sign in with. It opens the startpage only:
/// full access still needs an unlock.
#[model(route_key = "uuid", hooks)]
pub struct SsoProvider {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub name: String,
    /// The provider's own spelling, which ID tokens must repeat exactly.
    pub issuer: String,
    pub client_id: String,
    #[serde(skip)]
    pub client_secret: Encrypted<String>,
    pub scopes: String,
    pub button_label: Option<String>,
    #[default]
    pub enabled: bool,
    /// The provider's discovery document, kept for an hour. Use [`SsoProvider::current_discovery`].
    #[serde(skip)]
    pub discovery: Option<Discovery>,
    #[serde(skip)]
    pub discovered_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl SsoProvider {
    /// The login page's buttons: each provider that is on, and what to call it. Reads these
    /// columns alone, because a client secret that no longer decrypts (a changed APP_KEY) fails
    /// the whole model, and that must not take the password form down with it.
    pub async fn buttons() -> laravel::Result<Vec<(Uuid, String)>> {
        let rows: Vec<(Uuid, String, Option<String>)> = db::table("sso_providers")
            .select(["uuid", "name", "button_label"])
            .filter(col("enabled").eq(true))
            .order_by("name")
            .order_by("id")
            .get()
            .await?;

        Ok(rows
            .into_iter()
            .map(|(uuid, name, label)| (uuid, label.unwrap_or_else(|| format!("Continue with {name}"))))
            .collect())
    }

    /// Where the provider's endpoints are, asked again once the kept answer is an hour old, so
    /// guests opening the sign-in link can't make the hub call the provider every time.
    pub async fn current_discovery(&mut self) -> laravel::Result<Result<Discovery, oidc::Error>> {
        let hour_ago = laravel::now().timestamp() - 1.hour();
        if let Some(discovery) = &self.discovery
            && self.discovered_at.is_some_and(|at| at > hour_ago)
        {
            return Ok(Ok(discovery.clone()));
        }

        let discovery = match oidc::discover(&self.issuer).await {
            Ok(discovery) if discovery.issuer == self.issuer => discovery,
            Ok(discovery) => return Ok(Err(oidc::Error::IssuerChanged(discovery.issuer))),
            Err(error) => return Ok(Err(error)),
        };
        update!(self {
            discovery: Some(discovery.clone()),
            discovered_at: laravel::now().timestamp(),
        })
        .await?;

        Ok(Ok(discovery))
    }
}

crate::models::public_id!(SsoProvider);
