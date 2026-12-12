use laravel::hash::Password;
use laravel::inertia;
use laravel::model::create;
use laravel::prelude::*;

use crate::models::User;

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

pub async fn store(Valid(form): Valid<NewAccount>) -> laravel::Result<Redirect> {
    create!(User {
        name: &form.name,
        email: &form.email,
        password: &form.password,
    })
    .await?;

    inertia::flash("toast", format!("Account for {} created.", form.email))?;

    Ok(Redirect::back())
}
