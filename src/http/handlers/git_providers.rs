use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::json;

use crate::models::{GitProvider, Service};
use crate::support::git::{self, Api, GitError, ProviderKind};

#[laravel::input]
#[validate(authenticated)]
pub struct NewProvider {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(required, one_of("github", "forgejo"))]
    pub kind: String,
    #[validate(max_length(255))]
    pub base_url: Option<String>,
    #[validate(required, max_length(500))]
    pub token: String,
}

pub async fn index() -> laravel::Result<Page> {
    let mut providers = Vec::new();
    for provider in GitProvider::query().order_by(GitProvider::name.asc()).get().await? {
        let services = Service::query()
            .filter(Service::git_provider_id.eq(Some(provider.id)))
            .count()
            .await?;
        providers.push(json!({
            "uuid": provider.uuid,
            "name": provider.name,
            "kind": provider.kind,
            "base_url": provider.base_url,
            "account": provider.account,
            "services": services,
            "created_at": provider.created_at,
        }));
    }
    let kinds: Vec<_> = ProviderKind::ALL
        .into_iter()
        .map(|kind| json!({ "value": kind.slug(), "label": kind.label() }))
        .collect();

    Ok(inertia::render("Git/Index", props! { providers, kinds }))
}

/// Saves the account only after its token has answered once.
pub async fn store(Valid(form): Valid<NewProvider>) -> laravel::Result<Redirect> {
    let Some(kind) = ProviderKind::parse(&form.kind) else {
        invalid!(kind => "Pick GitHub or Forgejo.");
    };
    let base_url = match git::normalize_base_url(kind, form.base_url.as_deref().unwrap_or_default()) {
        Ok(url) => url,
        Err(message) => invalid!(base_url => message),
    };
    let token = form.token.trim();

    let account = match Api::new(kind, &base_url, token).account().await {
        Ok(account) => account,
        Err(GitError::Api(message)) => invalid!(token => message),
        Err(error) => invalid!(base_url => error.to_string()),
    };

    create!(GitProvider {
        name: &form.name,
        kind: kind.slug(),
        base_url: &base_url,
        account: &account,
        token: token,
    })
    .await?;
    inertia::flash("toast", format!("{} connected as {account}.", form.name))?;

    Ok(redirect!(index))
}

/// Forgets the token. Services built from it must be detached first.
pub async fn destroy(git_provider: GitProvider) -> laravel::Result<Redirect> {
    let in_use = Service::query()
        .filter(Service::git_provider_id.eq(Some(git_provider.id)))
        .exists()
        .await?;
    if in_use {
        inertia::flash("error", "Services still deploy from this account. Detach them first.")?;
        return Ok(Redirect::back());
    }

    git_provider.delete().await?;

    Ok(redirect!(index))
}
