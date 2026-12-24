use laravel::crypt::Encrypted;
use laravel::db::{self, col};
use laravel::model::{model, update};
use laravel::rate_limit::{self, Limit};
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};
use ring::hmac;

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
    /// Set on the provider that password logins were turned off for. See [`SsoProvider::is_required`].
    pub required_since: Option<Timestamp>,
    /// The provider's discovery document, kept for an hour. Use [`SsoProvider::current_discovery`].
    #[serde(skip)]
    pub discovery: Option<Discovery>,
    #[serde(skip)]
    pub discovered_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl SsoProvider {
    /// Whether password logins are refused. It hangs on one provider that is on, so losing that
    /// provider's row can't leave a hub nobody can sign in to. Decrypts nothing.
    pub async fn is_required() -> laravel::Result<bool> {
        Self::query()
            .filter(Self::enabled.eq(true))
            .filter(!Self::required_since.is_null())
            .exists()
            .await
    }

    /// Lets passwords log in again. Answers whether they were refused.
    pub async fn stop_requiring() -> laravel::Result<bool> {
        let changed = Self::query()
            .filter(!Self::required_since.is_null())
            .update()
            .required_since(None::<Timestamp>)
            .await?;

        Ok(changed > 0)
    }

    /// Stands for everything a sign-in depends on, so a session can tell whether the provider is
    /// still set up as it was when somebody last signed in. Keyed: it covers the client secret.
    pub fn registration(&self) -> String {
        let parts = serde_json::json!([self.issuer, self.client_id, &*self.client_secret, self.scopes]);
        let app_key = laravel::config().app.key.clone().unwrap_or_default();
        let key = hmac::Key::new(hmac::HMAC_SHA256, app_key.as_bytes());

        hex::encode(hmac::sign(&key, parts.to_string().as_bytes()))
    }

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
    /// guests opening the sign-in link can't make the hub call the provider every time. One that
    /// fails is asked six times a minute at most.
    pub async fn current_discovery(&mut self) -> laravel::Result<Result<Discovery, oidc::Error>> {
        let hour_ago = laravel::now().timestamp() - 1.hour();
        if let Some(discovery) = &self.discovery
            && self.discovered_at.is_some_and(|at| at > hour_ago)
        {
            return Ok(Ok(discovery.clone()));
        }

        let (failures, limit) = (format!("sso-discovery:{}", self.uuid), Limit::per_minute(6));
        if rate_limit::check(&failures, limit).await?.is_err() {
            return Ok(Err(oidc::Error::Resting));
        }
        let answer = match oidc::discover(&self.issuer).await {
            Ok(discovery) if discovery.issuer != self.issuer => Err(oidc::Error::IssuerChanged(discovery.issuer)),
            answer => answer,
        };
        let discovery = match answer {
            Ok(discovery) => discovery,
            Err(error) => {
                rate_limit::hit(&failures, limit).await?;
                return Ok(Err(error));
            }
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
