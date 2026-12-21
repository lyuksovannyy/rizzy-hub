use laravel::auth::Authenticated;
use laravel::db::Json;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::models::{HomeWidget, User};

#[laravel::input]
#[validate(authenticated)]
pub struct Layout {
    #[validate(min_items(1), max_items(24))]
    pub widgets: Vec<HomeWidget>,
}

/// Keeps the first of any duplicate id and drops widgets that would land on top of an earlier one.
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<Layout>,
) -> laravel::Result<Redirect> {
    let mut widgets: Vec<HomeWidget> = Vec::new();
    for widget in form.widgets.into_iter().map(|w| w.normalized().snapped()) {
        if !widgets.iter().any(|w| w.key() == widget.key() || w.overlaps(&widget)) {
            widgets.push(widget);
        }
    }
    update!(user {
        home_widgets: Json(widgets)
    })
    .await?;
    // The page leaves customize mode and drops its draft only on this, never on a refusal.
    inertia::flash("saved", "layout")?;

    Ok(Redirect::back())
}
