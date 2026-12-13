use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use hub_ops::Stack;

use crate::models::{GitProvider, Service, parse_env};
use crate::support::git::{Snapshot, Source};

#[laravel::input]
#[validate(authenticated)]
pub struct GitSource {
    #[validate(required, max_length(20))]
    pub git_provider: String,
    #[validate(required, max_length(201))]
    pub repository: String,
    #[validate(required, max_length(200))]
    pub branch: String,
    #[validate(required, max_length(300))]
    pub compose_path: String,
}

/// Points the service at a repository. The Compose file is read now, so a wrong path or a
/// refused token shows on the form instead of in the next deploy.
pub async fn update(mut service: Service, Valid(form): Valid<GitSource>) -> laravel::Result<Redirect> {
    let env = service.env.as_deref().cloned();
    let (provider, source, snapshot) = fetch(&form, env.as_deref()).await?;
    let secret = match service.webhook_secret.take() {
        Some(secret) => String::clone(&secret),
        None => hub_ops::hex(24),
    };

    update!(service {
        git_provider_id: Some(provider.id),
        repository: Some(source.repository),
        branch: Some(source.branch),
        compose_path: Some(source.path),
        commit: Some(snapshot.commit),
        compose: snapshot.compose,
        webhook_secret: Some(secret),
    })
    .await?;
    inertia::flash("toast", "Connected. Deploy to apply it.")?;

    Ok(Redirect::back())
}

/// Back to a Compose file edited by hand, starting from the last one fetched.
pub async fn destroy(mut service: Service) -> laravel::Result<Redirect> {
    update!(service {
        git_provider_id: None,
        repository: None,
        branch: None,
        compose_path: None,
        commit: None,
        webhook_secret: None,
    })
    .await?;
    inertia::flash("toast", "Detached. The Compose file is yours to edit again.")?;

    Ok(Redirect::back())
}

/// The provider, the checked source and its Compose file, or the form error that explains why not.
pub async fn fetch(form: &GitSource, env: Option<&str>) -> laravel::Result<(GitProvider, Source, Snapshot)> {
    let Some(provider) = form.git_provider.parse::<u64>().ok() else {
        invalid!(git_provider => "Pick a connected Git account.");
    };
    let Some(provider) = GitProvider::find(provider).await? else {
        invalid!(git_provider => "Pick a connected Git account.");
    };
    let source = match Source::new(&form.repository, &form.branch, &form.compose_path) {
        Ok(source) => source,
        Err(message) => invalid!(repository => message),
    };

    let snapshot = match provider.api().snapshot(&source).await {
        Ok(snapshot) => snapshot,
        Err(error) => invalid!(repository => error.to_string()),
    };
    if let Err(error) = Stack::parse("check", &snapshot.compose, &parse_env(env.unwrap_or_default())) {
        invalid!(compose_path => format!("{}: {error}", source.path));
    }

    Ok((provider, source, snapshot))
}
