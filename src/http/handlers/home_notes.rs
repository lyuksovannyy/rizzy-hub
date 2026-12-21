use laravel::auth::Authenticated;
use laravel::config::Section;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::ValidRequest;

use crate::config::hub::Hub;
use crate::models::{HomeWidget, User};
use crate::support::unlock;

#[laravel::input]
#[validate(authenticated)]
pub struct Note {
    #[validate(max_length(5000))]
    pub note: Option<String>,
}

/// Saves the note as it is typed. A note hidden while locked can't be written while locked either.
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    hub: Section<Hub>,
    session: Session,
    form: ValidRequest<Note>,
) -> laravel::Result<Redirect> {
    let (form, request) = form.into_parts();
    if !unlock::is_active(&session, &request, &hub) && !HomeWidget::reveals(&user.widgets(), &["notes"]) {
        laravel::abort!(403);
    }

    update!(user {
        home_note: form.note.filter(|n| !n.trim().is_empty())
    })
    .await?;

    Ok(Redirect::back())
}
