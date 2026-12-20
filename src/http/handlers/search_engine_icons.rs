use laravel::config::Section;
use laravel::http::File;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::support::engine_icons;

/// A search engine's own icon for the startpage, from the hub's 30-day copy.
pub async fn show(hub: Section<Hub>, Params(engine): Params<String>) -> laravel::Result<File> {
    let Some(icon) = engine_icons::find(&hub, &engine).await else {
        laravel::abort!(404);
    };

    Ok(File::new(icon.path).content_type(icon.content_type).with_headers([
        ("cache-control", "private, max-age=2592000"),
        ("x-content-type-options", "nosniff"),
        ("content-security-policy", "default-src 'none'"),
    ]))
}
