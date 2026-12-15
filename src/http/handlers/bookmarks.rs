use laravel::auth::Authenticated;
use laravel::model::{create, update};
use laravel::prelude::*;

use crate::models::{Bookmark, User};

#[laravel::input]
#[validate(authenticated)]
pub struct BookmarkForm {
    /// Optional: a bookmark without a name shows as its icon.
    #[validate(max_length(255))]
    pub title: Option<String>,
    /// A website, or a path in this hub such as /projects.
    #[validate(required, max_length(2000), regex(r"^(https?://[^\s]+|/[^\s/][^\s]*|/)$"))]
    pub url: String,
    #[validate(max_length(60))]
    pub category: Option<String>,
    /// The user's own icon as a small raster data: URL (no SVG, which can carry script); none means the site's favicon.
    #[validate(
        max_length(140_000),
        regex(r"^data:image/(png|jpeg|webp|gif|x-icon|vnd\.microsoft\.icon);base64,[A-Za-z0-9+/]+=*$")
    )]
    pub icon: Option<String>,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<BookmarkForm>,
) -> laravel::Result<Redirect> {
    create!(Bookmark {
        user: &user,
        title: form.title.as_deref().map(str::trim).unwrap_or_default(),
        url: &form.url,
        icon: form.icon.as_deref(),
        category: group_of(&form),
    })
    .await?;

    Ok(Redirect::back())
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut bookmark: Bookmark,
    Valid(form): Valid<BookmarkForm>,
) -> laravel::Result<Redirect> {
    if bookmark.user_id != user.id {
        laravel::abort!(404);
    }

    update!(bookmark {
        title: form.title.as_deref().map(str::trim).unwrap_or_default(),
        url: &form.url,
        icon: form.icon.as_deref(),
        category: group_of(&form),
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

fn group_of(form: &BookmarkForm) -> &str {
    form.category
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("General")
}
