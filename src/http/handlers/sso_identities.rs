use laravel::auth::Authenticated;
use laravel::db;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::prelude::*;

use crate::http::handlers::sso_logins;
use crate::models::{SsoIdentity, SsoProvider, User};
use crate::support::oidc::Person;

/// The settings page linking starts from and comes back to.
pub const PAGE: &str = "/settings/accounts";

/// Sends an unlocked account to the provider, to link whoever signs in there.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    session: Session,
    mut provider: SsoProvider,
) -> laravel::Result<Response> {
    if !provider.enabled {
        inertia::flash("error", format!("Turn {} on before linking it.", provider.name))?;
        return Ok(Redirect::to(PAGE).into_response());
    }

    match sso_logins::leave(&session, &mut provider, Some(&user)).await? {
        Ok(response) => Ok(response.into_response()),
        Err(error) => {
            inertia::flash("error", error.to_string())?;
            Ok(Redirect::to(PAGE).into_response())
        }
    }
}

/// Stores the link once the provider has answered. The caller has checked that `user` is the
/// one who asked, and still unlocked. `provider` is the copy the answer was checked against.
pub async fn link(user: &User, provider: &SsoProvider, person: Person) -> laravel::Result<Response> {
    let (kind, message) = db::transaction(async |_| {
        SsoProvider::take_turn().await?;
        // The subject means something only at the issuer that named it.
        match provider.unchanged().await? {
            Some(provider) => keep(user, &provider, person).await,
            None => Ok(("error", sso_logins::changed(provider))),
        }
    })
    .await?;
    inertia::flash(kind, message)?;

    Ok(Redirect::to(PAGE).into_response())
}

/// Answers what to tell the user, and how.
async fn keep(user: &User, provider: &SsoProvider, person: Person) -> laravel::Result<(&'static str, String)> {
    let taken = || {
        format!(
            "That {} account is already linked to another hub account.",
            provider.name
        )
    };
    let own = SsoIdentity::query()
        .filter(SsoIdentity::user_id.eq(user.id))
        .filter(SsoIdentity::sso_provider_id.eq(provider.id))
        .first()
        .await?;

    Ok(match (SsoIdentity::of_subject(provider, &person.subject).await?, own) {
        (Some(identity), _) if identity.user_id != user.id => ("error", taken()),
        (Some(mut identity), _) => {
            update!(identity { email: person.email }).await?;
            ("toast", format!("That {} account was already linked.", provider.name))
        }
        (None, Some(_)) => (
            "error",
            format!(
                "You signed in at {} as someone else than the account linked here. Unlink that one first.",
                provider.name
            ),
        ),
        (None, None) => {
            let created = create!(SsoIdentity {
                user,
                sso_provider: provider,
                subject: person.subject,
                email: person.email,
                linked_at: laravel::now().timestamp(),
            })
            .await;
            match created {
                Ok(_) => {
                    tracing::info!(provider = %provider.name, user = user.id, "linked a sign-in provider");
                    (
                        "toast",
                        format!("{} linked. You can sign in with it now.", provider.name),
                    )
                }
                Err(error) if db::is_unique_violation(&error) => ("error", taken()),
                Err(error) => return Err(error),
            }
        }
    })
}

pub async fn destroy(Authenticated(user): Authenticated<User>, identity: SsoIdentity) -> laravel::Result<Redirect> {
    if identity.user_id != user.id {
        laravel::abort!(404);
    }

    let only_way_in = db::transaction(async |_| {
        SsoProvider::take_turn().await?;
        let provider = SsoProvider::find_or_fail(identity.sso_provider_id).await?;
        if provider.enabled && provider.required_since.is_some() {
            return Ok(Some(provider));
        }
        identity.delete().await?;

        Ok(None)
    })
    .await?;
    if let Some(provider) = only_way_in {
        inertia::flash(
            "error",
            format!(
                "Password logins are off, so {} is how you get in. Allow passwords first.",
                provider.name
            ),
        )?;
        return Ok(Redirect::to(PAGE));
    }

    tracing::info!(user = user.id, "unlinked a sign-in provider");
    inertia::flash("toast", "Unlinked. That login no longer opens your account.")?;

    Ok(Redirect::to(PAGE))
}
