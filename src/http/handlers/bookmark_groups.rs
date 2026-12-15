use laravel::auth::Authenticated;
use laravel::model::update;
use laravel::prelude::*;

use crate::models::{Bookmark, User};

/// A group is just the name its bookmarks share, so it is named in the body rather than routed.
#[laravel::input]
#[validate(authenticated)]
pub struct GroupRename {
    #[validate(required, max_length(60))]
    pub name: String,
    #[validate(required, max_length(60))]
    pub to: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct GroupName {
    #[validate(required, max_length(60))]
    pub name: String,
}

/// Renaming into a group that exists merges the two.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<GroupRename>,
) -> laravel::Result<Redirect> {
    let to = form.to.trim();
    if !to.is_empty() {
        update!(Bookmark::query()
            .filter(Bookmark::user_id.eq(user.id))
            .filter(Bookmark::category.eq(&form.name)) {
            category: to,
        })
        .await?;
    }

    Ok(Redirect::back())
}

/// Removes the group with every bookmark in it.
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<GroupName>,
) -> laravel::Result<Redirect> {
    Bookmark::query()
        .filter(Bookmark::user_id.eq(user.id))
        .filter(Bookmark::category.eq(&form.name))
        .delete()
        .await?;

    Ok(Redirect::back())
}
