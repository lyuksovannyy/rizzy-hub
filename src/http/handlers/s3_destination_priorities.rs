use laravel::model::update;
use laravel::prelude::*;

use crate::models::S3Destination;

#[laravel::input]
#[validate(authenticated)]
pub struct Move {
    #[validate(required, one_of("up", "down"))]
    pub direction: String,
}

/// Moves a destination one place up or down, then renumbers all of them from zero.
pub async fn update(destination: S3Destination, Valid(form): Valid<Move>) -> laravel::Result<Redirect> {
    let mut destinations = S3Destination::by_priority().await?;
    let Some(index) = destinations.iter().position(|d| d.id == destination.id) else {
        laravel::abort!(404);
    };

    let target = match form.direction.as_str() {
        "up" => index.checked_sub(1),
        _ => Some(index + 1).filter(|&i| i < destinations.len()),
    };
    if let Some(target) = target {
        destinations.swap(index, target);
    }

    for (priority, destination) in destinations.iter_mut().enumerate() {
        let priority = priority as i64;
        if destination.priority != priority {
            update!(destination { priority }).await?;
        }
    }

    Ok(Redirect::back())
}
