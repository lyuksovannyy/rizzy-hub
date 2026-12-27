use laravel::model::update;
use laravel::prelude::*;

use crate::models::Server;
use crate::rules::{EntityColor, EntityIcon};

#[laravel::input]
#[validate(authenticated)]
pub struct Details {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(max_length(2000), EntityIcon)]
    pub icon: Option<String>,
    #[validate(EntityColor)]
    pub color: Option<String>,
}

/// What the hub calls a server and how it draws it. How it is reached is `servers::update`.
pub async fn update(mut server: Server, Valid(form): Valid<Details>) -> laravel::Result<Redirect> {
    update!(server {
        name: form.name,
        icon: form.icon,
        color: form.color,
    })
    .await?;

    Ok(Redirect::back())
}
