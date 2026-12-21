use laravel::auth::Authenticated;
use laravel::model::update;
use laravel::prelude::*;

use crate::models::User;

#[laravel::input]
#[validate(authenticated)]
pub struct Note {
    #[validate(max_length(5000))]
    pub note: Option<String>,
}

pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<Note>,
) -> laravel::Result<Redirect> {
    update!(user {
        home_note: form.note.filter(|n| !n.trim().is_empty())
    })
    .await?;

    Ok(Redirect::back())
}
