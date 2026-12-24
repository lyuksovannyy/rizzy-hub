use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Inertia, props};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::validation::ValidRequest;
use serde_json::json;

use crate::http::handlers::{home, sso_enforcements};
use crate::models::{SsoProvider, User};
use crate::support::unlock;

#[laravel::input]
#[validate(anyone)]
pub struct Login {
    #[transform(lowercase)]
    #[validate(required, email)]
    email: String,
    #[validate(required)]
    password: Password,
}

#[laravel::auth::page(login)]
pub async fn create() -> laravel::Result<Response> {
    if !User::query().exists().await? {
        return Ok(Redirect::to("/setup").into_response());
    }

    let providers: Vec<_> = SsoProvider::buttons()
        .await?
        .into_iter()
        .map(|(uuid, label)| json!({ "uuid": uuid, "label": label }))
        .collect();

    let way_out = SsoProvider::is_required().await?.then(sso_enforcements::way_out);

    Ok(inertia::render("auth/Login", props! { providers, wayOut => way_out }).into_response())
}

pub async fn store(auth: Auth<User>, login: ValidRequest<Login>) -> laravel::Result<Redirect> {
    if SsoProvider::is_required().await? {
        inertia::flash("error", "Password logins are off. Sign in with a provider.")?;
        return Ok(Redirect::to("/login"));
    }

    let limit = Limit::per_minute(5);
    let key = format!("login:{}|{}", login.email, login.request().ip());

    rate_limit::check(&key, limit).await??;

    if let Err(error) = auth.attempt(&login.email, &login.password).remember(true).await {
        rate_limit::hit(&key, limit).await?;
        return Err(error);
    }

    rate_limit::clear(&key).await?;

    Ok(Redirect::intended(home::show, ()))
}

pub async fn destroy(auth: Auth<User>, session: Session, inertia: Inertia) -> laravel::Result<Redirect> {
    unlock::revoke(&session);
    auth.logout().await?;
    inertia.clear_history();

    Ok(Redirect::to("/login").without_cookie(unlock::COOKIE))
}
