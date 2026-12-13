use laravel::model::update;
use laravel::prelude::*;

use crate::models::Appearance;

#[laravel::input]
#[validate(authenticated)]
pub struct ThemeChoice {
    #[validate(required, one_of("dark", "light", "system"))]
    pub theme: String,
}

/// The sidebar's dark/light/system switch, which is open on the startpage too.
pub async fn update(Valid(form): Valid<ThemeChoice>) -> laravel::Result<Redirect> {
    let mut appearance = Appearance::current_or_create().await?;
    update!(appearance { theme: form.theme }).await?;

    Ok(Redirect::back())
}
