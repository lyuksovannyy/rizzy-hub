use laravel::auth::Authenticated;
use laravel::model::create;
use laravel::prelude::*;

use crate::models::{Bookmark, User};

#[laravel::input]
#[validate(authenticated)]
pub struct NewBookmark {
    #[validate(required, max_length(255))]
    pub title: String,
    /// A website, or a path in this hub such as /projects.
    #[validate(required, max_length(2000), regex(r"^(https?://[^\s]+|/[^\s/][^\s]*|/)$"))]
    pub url: String,
    #[validate(max_length(60))]
    pub category: Option<String>,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<NewBookmark>,
) -> laravel::Result<Redirect> {
    create!(Bookmark {
        user: &user,
        title: &form.title,
        url: &form.url,
        category: form.category.as_deref().unwrap_or("General"),
    })
    .await?;

    Ok(Redirect::back())
}

pub async fn destroy(Authenticated(user): Authenticated<User>, bookmark: Bookmark) -> laravel::Result<Redirect> {
    if bookmark.user_id != user.id {
        laravel::abort!(404);
    }

    bookmark.delete().await?;

    Ok(Redirect::back())
}
