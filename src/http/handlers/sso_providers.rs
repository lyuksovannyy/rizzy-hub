use laravel::config::Section;
use laravel::db;
use laravel::inertia;
use laravel::model::{FillValue, create, update};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, invalid};
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::http::handlers::{sso_enforcements, sso_identities};
use crate::models::{ClientSecret, SsoIdentity, SsoProvider, User};
use crate::support::oidc::{self, Discovery};
use crate::support::sso_wiring;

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

/// Where the list was before accounts and providers shared a page.
pub async fn index() -> Redirect {
    Redirect::to(sso_identities::PAGE)
}

/// Every provider as the list shows it to `user`, and whether only they open the hub.
pub async fn overview(user: &User, session: &Session) -> laravel::Result<(Vec<Value>, Value)> {
    let identities = SsoIdentity::query().get().await?;
    let proven = sso_enforcements::proven(session, user).await?;
    let on: Vec<_> = SsoProvider::query()
        .filter(SsoProvider::enabled.eq(true))
        .pluck(SsoProvider::id)
        .await?;
    let unlinked: Vec<_> = User::query()
        .order_by(User::id.asc())
        .get()
        .await?
        .into_iter()
        .filter(|account| {
            !identities
                .iter()
                .any(|i| i.user_id == account.id && on.contains(&i.sso_provider_id))
        })
        .map(|account| account.email)
        .collect();
    let enforcement = json!({
        "on": SsoProvider::is_required().await?,
        "proven": proven.map(|provider| provider.name),
        "command": sso_enforcements::way_out(),
        "unlinked": unlinked,
    });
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

    Ok((providers, enforcement))
}

/// Saves the provider only after its discovery document has answered once.
pub async fn store(request: Request) -> laravel::Result<Redirect> {
    create(request).await.or_else(send_back)
}

pub async fn update(provider: SsoProvider, request: Request) -> laravel::Result<Redirect> {
    change(provider, request).await.or_else(send_back)
}

/// Returns a refused form without what was typed. The browser still has that, and the session
/// would keep the client secret in plain text.
fn send_back(error: laravel::Error) -> laravel::Result<Redirect> {
    match error.downcast_ref::<InvalidInput>() {
        Some(invalid) => Ok(Redirect::back().with_errors(invalid)),
        None => Err(error),
    }
}

async fn create(request: Request) -> laravel::Result<Redirect> {
    let form: ProviderForm = request.validate().await?;
    let Some(client_secret) = secret(&form) else {
        invalid!(client_secret => "The client secret is required.");
    };
    let (discovery, on_local_network) = discover(&form).await?;

    create!(SsoProvider {
        name: &form.name,
        issuer: &discovery.issuer,
        client_id: form.client_id.trim(),
        client_secret,
        scopes: scopes(&form),
        button_label: label(&form),
        enabled: true,
        on_local_network: Some(on_local_network),
        discovery: Some(discovery.clone()),
        discovered_at: laravel::now().timestamp(),
    })
    .await?;
    inertia::flash(
        "toast",
        format!("{} added. Link your account to sign in with it.", form.name),
    )?;

    Ok(Redirect::to(sso_identities::PAGE))
}

async fn change(provider: SsoProvider, request: Request) -> laravel::Result<Redirect> {
    let form: ProviderForm = request.validate().await?;
    if provider.required_since.is_some() {
        refuse_a_way_out(&provider, &form)?;
    }
    // The provider is asked only when its address changes, so it can be turned off while down.
    let (issuer, local) = if form.issuer.trim() != provider.issuer {
        let (discovery, local) = discover(&form).await?;
        (discovery.issuer, Some(local))
    } else if form.enabled {
        let local = oidc::is_on_local_network(&provider.issuer).await;
        (provider.issuer.clone(), local)
    } else {
        (provider.issuer.clone(), None)
    };

    let opened = db::transaction(async |_| {
        SsoProvider::take_turn().await?;
        save(SsoProvider::find_or_fail(provider.id).await?, &form, issuer, local).await
    })
    .await?;
    let note = if opened {
        " Its issuer is on a local network now, so the hub follows its addresses there."
    } else {
        ""
    };
    inertia::flash("toast", format!("{} saved.{note}", form.name))?;

    Ok(Redirect::to(sso_identities::PAGE))
}

/// Decides on the row as it is now: it may have been linked, or become the only way in, while its
/// new issuer was asked. `local` is whether the issuer is on a local network, if that is known.
/// Answers whether this save let the provider onto local networks.
async fn save(
    mut provider: SsoProvider,
    form: &ProviderForm,
    issuer: String,
    local: Option<bool>,
) -> laravel::Result<bool> {
    if provider.required_since.is_some() {
        refuse_a_way_out(&provider, form)?;
    }
    if issuer != provider.issuer {
        let linked = SsoIdentity::query()
            .filter(SsoIdentity::sso_provider_id.eq(provider.id))
            .exists()
            .await?;
        // A subject means something only at its own issuer: elsewhere it may be another person.
        if linked {
            invalid!(issuer => "Accounts are linked through this issuer. Add the new one as its own provider.");
        }
    }
    let moved = issuer != provider.issuer || form.client_id.trim() != provider.client_id;
    let client_secret = match secret(form) {
        Some(secret) => FillValue::<ClientSecret>::fill(secret).await?,
        // The next sign-in sends it to the token endpoint that the new issuer names.
        None if moved => {
            invalid!(client_secret => "The stored secret belongs to the old issuer and client ID. Enter the new one.")
        }
        None => provider.client_secret.clone(),
    };
    let before = provider.on_local_network;
    // The only way in may gain addresses it reaches, but never lose any.
    let kept = provider.required_since.is_some() && before == Some(true);
    let on_local_network = local.map(|local| local || kept).or(before);

    update!(provider {
        name: &form.name,
        issuer,
        client_id: form.client_id.trim(),
        client_secret,
        scopes: scopes(form),
        button_label: label(form),
        enabled: form.enabled,
        on_local_network,
        discovery: None::<Discovery>,
    })
    .await?;

    Ok(before == Some(false) && on_local_network == Some(true))
}

/// Takes every account's link with it. Passwords keep working.
pub async fn destroy(hub: Section<Hub>, provider: SsoProvider) -> laravel::Result<Redirect> {
    let only_way_in = db::transaction(async |_| {
        SsoProvider::take_turn().await?;
        let now = SsoProvider::find_or_fail(provider.id).await?;
        if now.required_since.is_some() {
            return Ok(true);
        }
        now.delete().await?;

        Ok(false)
    })
    .await?;
    if only_way_in {
        inertia::flash(
            "error",
            format!(
                "Password logins are off and rest on {}. Allow passwords first, then remove it.",
                provider.name
            ),
        )?;
        return Ok(Redirect::to(sso_identities::PAGE));
    }

    sso_wiring::provider_removed(&hub).await?;
    inertia::flash("toast", format!("{} removed.", provider.name))?;

    Ok(Redirect::to(sso_identities::PAGE))
}

/// While password logins are off, the provider they rest on stays as it was when it was proven:
/// a mistyped secret would shut everyone out.
fn refuse_a_way_out(provider: &SsoProvider, form: &ProviderForm) -> laravel::Result<()> {
    const WHY: &str = "Password logins are off and rest on this. Allow passwords first, then change it.";

    if !form.enabled {
        invalid!(enabled => WHY);
    }
    if form.issuer.trim() != provider.issuer {
        invalid!(issuer => WHY);
    }
    if form.client_id.trim() != provider.client_id {
        invalid!(client_id => WHY);
    }
    // A secret that is already lost can only get better.
    let stored = provider.client_secret.reveal();
    if stored.is_some_and(|stored| secret(form).is_some_and(|secret| secret != stored)) {
        invalid!(client_secret => WHY);
    }
    if scopes(form) != provider.scopes {
        invalid!(scopes => WHY);
    }

    Ok(())
}

/// The provider's discovery document, and whether its issuer is on a local network.
async fn discover(form: &ProviderForm) -> laravel::Result<(Discovery, bool)> {
    let local = oidc::is_on_local_network(&form.issuer).await.unwrap_or(false);
    let discovery = match oidc::discover(&form.issuer, local).await {
        Ok(discovery) => discovery,
        Err(error) => invalid!(issuer => error.to_string()),
    };
    if let Err(error) = discovery.check_endpoints(local).await {
        invalid!(issuer => error.to_string());
    }

    Ok((discovery, local))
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
