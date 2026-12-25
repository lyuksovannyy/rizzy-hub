use laravel::crypt;
use laravel::db::{self, col};
use laravel::model::{FillValue, model, update};
use laravel::prelude::Newtype;
use laravel::rate_limit::{self, Limit};
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};
use ring::hmac;

use crate::support::oidc::{self, Access, Discovery};
use crate::support::sso_wiring;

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
    pub client_secret: ClientSecret,
    pub scopes: String,
    pub button_label: Option<String>,
    #[default]
    pub enabled: bool,
    /// Set on the provider that password logins were turned off for. See [`SsoProvider::is_required`].
    pub required_since: Option<Timestamp>,
    /// Whether the issuer was on a local network when an account saved it, which is what lets its
    /// endpoints be on one. Use [`SsoProvider::reaches_local_networks`].
    #[serde(skip)]
    pub on_local_network: Option<bool>,
    /// The provider's discovery document, kept for an hour. Use [`SsoProvider::current_discovery`].
    #[serde(skip)]
    pub discovery: Option<Discovery>,
    #[serde(skip)]
    pub discovered_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A client secret as the database keeps it: encrypted. Unlike `Encrypted`, it loads even when
/// APP_KEY has changed, so a provider whose secret is lost can still be shown, repaired and removed.
#[derive(Clone, PartialEq, Newtype)]
pub struct ClientSecret(String);

impl ClientSecret {
    /// The plain secret, or `None` when no key the hub has opens it.
    pub fn reveal(&self) -> Option<String> {
        crypt::decrypt_string(&self.0).ok()
    }
}

impl std::fmt::Debug for ClientSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClientSecret([encrypted])")
    }
}

impl FillValue<ClientSecret> for &str {
    fn fill(self) -> impl Future<Output = laravel::Result<ClientSecret>> + Send + 'static {
        let encrypted = crypt::encrypt_string(self);

        async move { encrypted.map(ClientSecret) }
    }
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

    /// Makes whatever changes how people get in wait for its turn: call it first in a transaction,
    /// and read what the change rests on after it. It writes because SQLite has no row locks, and
    /// it takes every provider so that no two callers can wait for each other.
    pub async fn take_turn() -> laravel::Result<()> {
        db::query!("UPDATE sso_providers SET updated_at = updated_at")
            .update()
            .await?;

        Ok(())
    }

    /// The provider as it is now, unless it was turned off, removed or set up anew since this copy
    /// was read. What it said about a person counts only while this answers.
    pub async fn unchanged(&self) -> laravel::Result<Option<Self>> {
        let now = Self::find(self.id).await?;

        Ok(now.filter(|now| now.enabled && now.registration() == self.registration()))
    }

    /// Stands for everything a sign-in depends on, so a session can tell whether the provider is
    /// still set up as it was when somebody last signed in. Keyed: it covers the client secret.
    pub fn registration(&self) -> String {
        let parts = serde_json::json!([self.issuer, self.client_id, self.client_secret.reveal(), self.scopes]);
        let app_key = laravel::config().app.key.clone().unwrap_or_default();
        let key = hmac::Key::new(hmac::HMAC_SHA256, app_key.as_bytes());

        hex::encode(hmac::sign(&key, parts.to_string().as_bytes()))
    }

    /// The login page's buttons: each provider that is on, and what to call it.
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

    /// Whether requests for this provider may end on a local network. A row from before this was
    /// kept settles it once, at its first use. From then on only saving the provider changes it.
    pub async fn reaches_local_networks(&mut self) -> laravel::Result<bool> {
        if self.on_local_network.is_none()
            && let Some(local) = oidc::is_on_local_network(&self.issuer).await
        {
            Self::query()
                .filter(Self::id.eq(self.id))
                .filter(Self::issuer.eq(&self.issuer))
                .filter(Self::on_local_network.is_null())
                .update()
                .on_local_network(Some(local))
                .await?;
            self.on_local_network = Some(local);
        }

        Ok(self.on_local_network.unwrap_or(false))
    }

    /// What the hub may connect to for this provider besides the public internet.
    pub async fn access(&mut self) -> laravel::Result<Access> {
        Ok(match sso_wiring::own_host(self).await? {
            // Its one name is let through by itself, so it opens no network as a whole.
            Some(own) => Access {
                local_networks: self.on_local_network.unwrap_or(false),
                own: Some(own),
            },
            None => self.reaches_local_networks().await?.into(),
        })
    }

    /// Where the provider's endpoints are, asked again once the kept answer is an hour old, so
    /// guests opening the sign-in link can't make the hub call the provider every time. One that
    /// fails is asked six times a minute at most.
    pub async fn current_discovery(&mut self) -> laravel::Result<Result<Discovery, oidc::Error>> {
        let hour_ago = laravel::now().timestamp() - 1.hour();
        if let Some(discovery) = &self.discovery
            // A request that was slow while the issuer changed may have stored the old one's...
            && discovery.issuer == self.issuer
            && self.discovered_at.is_some_and(|at| at > hour_ago)
        {
            return Ok(Ok(discovery.clone()));
        }

        let (failures, limit) = (format!("sso-discovery:{}", self.uuid), Limit::per_minute(6));
        if rate_limit::check(&failures, limit).await?.is_err() {
            return Ok(Err(oidc::Error::Resting));
        }
        let access = self.access().await?;
        let answer = match oidc::discover(&self.issuer, access).await {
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
