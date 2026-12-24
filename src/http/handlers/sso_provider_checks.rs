use laravel::inertia;
use laravel::prelude::*;

use crate::http::handlers::sso_identities;
use crate::models::SsoProvider;
use crate::support::oidc;

/// Asks the provider for its discovery document and its keys, and says exactly what is wrong.
pub async fn store(provider: SsoProvider) -> laravel::Result<Redirect> {
    match oidc::probe(&provider.issuer).await {
        Ok(keys) => inertia::flash(
            "toast",
            format!(
                "{} answers, with {keys} signing {} the hub can check. Its client ID and secret are checked when someone signs in.",
                provider.name,
                if keys == 1 { "key" } else { "keys" },
            ),
        )?,
        Err(error) => inertia::flash("error", format!("{} can't sign anyone in. {error}", provider.name))?,
    }

    Ok(Redirect::to(sso_identities::PAGE))
}
