use laravel::crypt::Encrypted;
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
    pub fn label(&self) -> String {
        self.button_label
            .clone()
            .unwrap_or_else(|| format!("Continue with {}", self.name))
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
