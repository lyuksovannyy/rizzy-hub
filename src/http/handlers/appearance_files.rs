use laravel::config::Section;
use laravel::http::File;
use laravel::prelude::*;

use crate::config::hub::Hub;
use crate::models::Appearance;

/// The background and favicon. Public, because the sign-in page shows them too.
pub async fn show(hub: Section<Hub>, Params(file): Params<String>) -> laravel::Result<File> {
    let appearance = Appearance::current().await?;
    let name = match (file.as_str(), &appearance) {
        ("background", Some(a)) => a.background.clone(),
        ("favicon", Some(a)) => a.favicon.clone(),
        _ => None,
    };
    let Some(name) = name else {
        laravel::abort!(404);
    };

    Ok(File::new(hub.data_dir().join("appearance").join(name)))
}
