use laravel::auth::Authenticated;
use laravel::model::create;
use laravel::prelude::*;

use crate::models::{Panel, User};

#[laravel::input]
#[validate(authenticated)]
pub struct NewPanel {
    #[validate(required, max_length(255))]
    pub title: String,
    #[validate(required, url, max_length(2000))]
    pub url: String,
    #[validate(min_value(100), max_value(1200))]
    pub height: Option<i64>,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<NewPanel>,
) -> laravel::Result<Redirect> {
    create!(Panel {
        user: &user,
        title: &form.title,
        url: &form.url,
        height: form.height.unwrap_or(300),
    })
    .await?;

    Ok(Redirect::back())
}

pub async fn destroy(Authenticated(user): Authenticated<User>, panel: Panel) -> laravel::Result<Redirect> {
    if panel.user_id != user.id {
        laravel::abort!(404);
    }

    panel.delete().await?;

    Ok(Redirect::back())
}
