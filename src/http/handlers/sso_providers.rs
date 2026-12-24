use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::models::{SsoIdentity, SsoProvider, User};
use crate::support::oidc::{self, Discovery};

#[laravel::input]
#[validate(authenticated)]
pub struct ProviderForm {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(required, max_length(255))]
    pub issuer: String,
    #[validate(required, max_length(255))]
    pub client_id: String,
    /// Required when adding; left empty on edit to keep the stored secret.
    #[validate(max_length(1000))]
    pub client_secret: Option<String>,
    #[validate(max_length(255))]
    pub scopes: Option<String>,
    #[validate(max_length(60))]
    pub button_label: Option<String>,
    /// Only read on edit: a new provider starts on.
    #[serde(default)]
    pub enabled: bool,
}

pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let identities = SsoIdentity::query().get().await?;
    let providers: Vec<_> = SsoProvider::query()
        .order_by(SsoProvider::name.asc())
        .order_by(SsoProvider::id.asc())
        .get()
        .await?
        .into_iter()
        .map(|provider| {
            let linked = || identities.iter().filter(|i| i.sso_provider_id == provider.id);
            json!({
                "accounts": linked().count(),
                "identity": linked().find(|i| i.user_id == user.id),
                "provider": provider,
            })
        })
        .collect();

    Ok(inertia::render(
        "Settings/SignIn",
        props! { providers, redirect_uri => oidc::redirect_uri() },
    ))
}

/// Saves the provider only after its discovery document has answered once.
pub async fn store(Valid(form): Valid<ProviderForm>) -> laravel::Result<Redirect> {
    let Some(client_secret) = secret(&form) else {
        invalid!(client_secret => "The client secret is required.");
    };
    let discovery = discover(&form).await?;

    create!(SsoProvider {
        name: &form.name,
        issuer: &discovery.issuer,
        client_id: form.client_id.trim(),
        client_secret,
        scopes: scopes(&form),
        button_label: label(&form),
        enabled: true,
        discovery: Some(discovery.clone()),
        discovered_at: laravel::now().timestamp(),
    })
    .await?;
    inertia::flash(
        "toast",
        format!("{} added. Link your account to sign in with it.", form.name),
    )?;

    Ok(redirect!(index))
}

pub async fn update(mut provider: SsoProvider, Valid(form): Valid<ProviderForm>) -> laravel::Result<Redirect> {
    // The provider is asked only when its address changes, so it can be turned off while down.
    if form.issuer.trim() != provider.issuer {
        let discovery = discover(&form).await?;
        let linked = SsoIdentity::query()
            .filter(SsoIdentity::sso_provider_id.eq(provider.id))
            .exists()
            .await?;
        // A subject means something only at its own issuer: elsewhere it may be another person.
        if linked && discovery.issuer != provider.issuer {
            invalid!(issuer => "Accounts are linked through this issuer. Add the new one as its own provider.");
        }
        update!(provider {
            issuer: &discovery.issuer
        })
        .await?;
    }

    update!(provider {
        name: &form.name,
        client_id: form.client_id.trim(),
        scopes: scopes(&form),
        button_label: label(&form),
        enabled: form.enabled,
        discovery: None::<Discovery>,
    })
    .await?;
    if let Some(client_secret) = secret(&form) {
        update!(provider { client_secret }).await?;
    }
    inertia::flash("toast", format!("{} saved.", form.name))?;

    Ok(redirect!(index))
}

/// Takes every account's link with it. Passwords keep working.
pub async fn destroy(provider: SsoProvider) -> laravel::Result<Redirect> {
    let name = provider.name.clone();
    provider.delete().await?;
    inertia::flash("toast", format!("{name} removed."))?;

    Ok(redirect!(index))
}

async fn discover(form: &ProviderForm) -> laravel::Result<Discovery> {
    match oidc::discover(&form.issuer).await {
        Ok(discovery) => Ok(discovery),
        Err(error) => invalid!(issuer => error.to_string()),
    }
}

fn secret(form: &ProviderForm) -> Option<&str> {
    form.client_secret
        .as_deref()
        .map(str::trim)
        .filter(|secret| !secret.is_empty())
}

fn label(form: &ProviderForm) -> Option<&str> {
    form.button_label
        .as_deref()
        .map(str::trim)
        .filter(|label| !label.is_empty())
}

/// Without `openid` a provider sends no ID token, so it is always asked for.
fn scopes(form: &ProviderForm) -> String {
    let asked = form.scopes.as_deref().unwrap_or_default();
    let mut scopes = vec!["openid"];
    for scope in asked.split_whitespace() {
        if !scopes.contains(&scope) {
            scopes.push(scope);
        }
    }
    if scopes.len() == 1 && asked.trim().is_empty() {
        scopes.push("email");
    }

    scopes.join(" ")
}
