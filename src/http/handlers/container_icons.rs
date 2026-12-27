use laravel::config::Section;
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::config::hub::Hub;
use crate::support::container_icons;

/// The hub's copy of a container's icon. Home shows it while locked, so this never asks a machine
/// and says no more about a service than whether it has a picture.
pub async fn show(
    hub: Section<Hub>,
    Params((service, name)): Params<(String, String)>,
) -> laravel::Result<impl IntoResponse> {
    let Ok(service) = service.parse::<Uuid>() else {
        laravel::abort!(404);
    };
    let Some(bytes) = container_icons::stored(&hub, service, &name).await else {
        laravel::abort!(404);
    };
    let Some(content_type) = container_icons::image_type(&bytes) else {
        laravel::abort!(404);
    };

    Ok((
        [
            ("content-type", content_type),
            // Its address changes with the picture.
            ("cache-control", "private, max-age=31536000, immutable"),
            ("x-content-type-options", "nosniff"),
            ("content-security-policy", "default-src 'none'"),
        ],
        bytes,
    ))
}
