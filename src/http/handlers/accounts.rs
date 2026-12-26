use std::collections::HashMap;

use laravel::auth::{Auth, Authenticated};
use laravel::db::{self, col};
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde_json::json;

use crate::http::handlers::sso_identities::PAGE;
use crate::http::handlers::sso_providers;
use crate::models::{SsoIdentity, SsoProvider, User};
use crate::support::{account_sessions, oidc, unlock};

/// Any account may create another. Accounts are equal workspaces, not a security boundary.
#[laravel::input]
#[validate(authenticated)]
pub struct NewAccount {
    #[validate(required, max_length(255))]
    name: String,
    #[transform(lowercase)]
    #[validate(required, email, unique(User::email))]
    email: String,
    #[validate(required, password, confirmed)]
    password: Password,
}

/// Who opens the hub, and with what: the accounts, and the providers that sign them in.
pub async fn index(Authenticated(user): Authenticated<User>, session: Session) -> laravel::Result<Page> {
    let seen: Vec<(u64, Timestamp)> = db::table(laravel::config().session.table.as_str())
        .select(["user_id", "last_activity"])
        .filter(!col("user_id").is_null())
        .order_by("last_activity")
        .get()
        .await?;
    // The latest of each account's sessions wins...
    let seen: HashMap<_, _> = seen.into_iter().collect();
    let linked: Vec<_> = SsoIdentity::query().pluck(SsoIdentity::user_id).await?;
    let accounts: Vec<_> = User::query()
        .order_by(User::id.asc())
        .get()
        .await?
        .into_iter()
        .map(|account| {
            json!({
                "uuid": account.uuid,
                "name": account.name,
                "email": account.email,
                "you": account.id == user.id,
                "linked": linked.contains(&account.id),
                "last_seen": seen.get(&account.id),
                "created_at": account.created_at,
            })
        })
        .collect();

    let (providers, enforcement) = sso_providers::overview(&user, &session).await?;

    Ok(inertia::render(
        "Settings/Accounts",
        props! { accounts, providers, enforcement, redirect_uri => oidc::redirect_uri() },
    ))
}

pub async fn store(Valid(form): Valid<NewAccount>) -> laravel::Result<Redirect> {
    // A new account links a provider only after it has signed in, and it couldn't.
    if SsoProvider::is_required().await? {
        invalid!(email => "Password logins are off, so a new account could never sign in. Allow passwords in Settings › Accounts and sign-in first.");
    }

    create!(User {
        name: &form.name,
        email: &form.email,
        password: &form.password,
    })
    .await?;

    inertia::flash("toast", format!("Account for {} created.", form.email))?;

    Ok(Redirect::to(PAGE))
}

/// Deletes an account with its startpage, passkeys and links, and signs it out everywhere. What
/// the hub runs belongs to no account and stays.
pub async fn destroy(auth: Auth<User>, session: Session, account: User) -> laravel::Result<Response> {
    let user = auth.user().await?.or_abort(401)?;
    let own = account.id == user.id;
    let email = account.email.clone();

    // Locked, so two accounts that delete each other at once can't leave none, and password logins
    // can't be turned off on a link that goes with its account.
    let refusal = db::transaction(async |_| {
        SsoProvider::take_turn().await?;
        let others: Vec<u64> = User::query()
            .lock_for_update()
            .pluck(User::id)
            .await?
            .into_iter()
            .filter(|id| *id != account.id)
            .collect();
        if others.is_empty() {
            return Ok(Some("The last account can't be deleted: nobody could open the hub."));
        }
        if SsoProvider::is_required().await? && !SsoIdentity::opens_for_any(&others).await? {
            return Ok(Some(
                "Password logins are off and no other account is linked. Allow passwords in Settings › Accounts and sign-in first.",
            ));
        }
        account_sessions::end(&account, |_| true).await?;
        account.delete().await?;

        Ok(None)
    })
    .await?;
    if let Some(refusal) = refusal {
        inertia::flash("error", refusal)?;
        return Ok(Redirect::back().into_response());
    }
    tracing::warn!(user = user.id, email, "deleted an account");

    if own {
        unlock::revoke(&session);
        auth.logout().await?;
        inertia::clear_history()?;
        inertia::flash("toast", "Your account is deleted.")?;
        return Ok(Redirect::to("/login").without_cookie(unlock::COOKIE).into_response());
    }
    inertia::flash("toast", format!("Account {email} deleted."))?;

    Ok(Redirect::to(PAGE).into_response())
}
