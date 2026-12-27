use laravel::model::update;
use laravel::prelude::*;

use crate::models::Service;
use crate::rules::{EntityColor, EntityIcon};

#[laravel::input]
#[validate(authenticated)]
pub struct Details {
    #[validate(required, max_length(60))]
    pub name: String,
    #[validate(max_length(200))]
    pub summary: Option<String>,
    #[validate(max_length(2000), EntityIcon)]
    pub icon: Option<String>,
    #[validate(EntityColor)]
    pub color: Option<String>,
}

/// What the hub calls a service and how it draws it. Its containers are known by `app_name`, which stays.
pub async fn update(service: Service, Valid(form): Valid<Details>) -> laravel::Result<Redirect> {
    // `updated_at` says when what runs last changed: the live status throws away every look from before it.
    // Only a query keeps the time it is given; saving the model would stamp the present one...
    let changed_at = service.updated_at;
    update!(Service::query().filter(Service::id.eq(service.id)) {
        name: &form.name,
        summary: form.summary,
        icon: form.icon,
        color: form.color,
        updated_at: changed_at,
    })
    .await?;

    Ok(Redirect::back())
}
