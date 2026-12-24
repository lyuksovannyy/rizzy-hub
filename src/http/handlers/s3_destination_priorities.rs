use laravel::model::update;
use laravel::prelude::*;

use crate::models::S3Destination;

#[laravel::input]
#[validate(authenticated)]
pub struct Move {
    /// The new place in the whole list, counted from zero...
    #[validate(required, min_value(0))]
    pub position: i64,
}

/// Moves a destination to a place in the list, then renumbers all of them from zero.
pub async fn update(destination: S3Destination, Valid(form): Valid<Move>) -> laravel::Result<Redirect> {
    let mut destinations = S3Destination::by_priority().await?;
    let Some(index) = destinations.iter().position(|d| d.id == destination.id) else {
        laravel::abort!(404);
    };

    let target = usize::try_from(form.position).unwrap_or(usize::MAX);
    let moved = destinations.remove(index);
    destinations.insert(target.min(destinations.len()), moved);

    for (priority, destination) in destinations.iter_mut().enumerate() {
        let priority = priority as i64;
        if destination.priority != priority {
            update!(destination { priority }).await?;
        }
    }

    Ok(Redirect::back())
}
