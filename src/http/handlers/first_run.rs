use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::models::User;
use crate::support::first_run;

#[laravel::input]
#[validate(anyone)]
pub struct FirstAccount {
    #[validate(required)]
    code: String,
    #[validate(required, max_length(255))]
    name: String,
    #[transform(lowercase)]
    #[validate(required, email)]
    email: String,
    #[validate(required, password, confirmed)]
    password: Password,
}

pub async fn create() -> laravel::Result<Response> {
    if User::query().exists().await? {
        return Ok(Redirect::to("/login").into_response());
    }

    first_run::code();

    Ok(inertia::render("auth/Setup", props! {}).into_response())
}

pub async fn store(auth: Auth<User>, Valid(form): Valid<FirstAccount>) -> laravel::Result<Redirect> {
    if User::query().exists().await? {
        laravel::abort!(404);
    }

    if !first_run::matches(&form.code) {
        invalid!(code => "That setup code is wrong. It is printed in the server log.");
    }

    let user = create!(User {
        name: &form.name,
        email: &form.email,
        password: &form.password,
    })
    .await?;

    auth.login(&user).remember(true).await?;

    Ok(Redirect::to("/"))
}
