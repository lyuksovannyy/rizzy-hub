use laravel::config::Section;
use laravel::http::UploadedFile;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::config::hub::Hub;
use crate::models::Appearance;
use crate::models::appearance::{ACCENTS, FONTS};

#[laravel::input]
#[validate(authenticated)]
pub struct AppearanceForm {
    #[validate(max_length(40))]
    pub panel_name: Option<String>,
    #[validate(required, one_of("dark", "light", "system"))]
    pub theme: String,
    #[validate(required, max_length(20))]
    pub accent: String,
    #[validate(required, one_of("none", "small", "medium", "large"))]
    pub radius: String,
    /// A preset key or the name of a font installed on the viewer's computer.
    #[validate(required, regex(r"\A[A-Za-z0-9 \-]{1,40}\z"))]
    pub font: String,
    #[validate(required, one_of("normal", "duotone", "fill", "pixelated"))]
    pub icon_style: String,
    #[validate(required, min_value(40), max_value(90))]
    pub background_dim: i64,
    #[validate(mimes("jpg", "png", "webp", "gif", "mp4", "webm"), max_kilobytes(51200))]
    pub background: Option<UploadedFile>,
    #[serde(default)]
    pub remove_background: bool,
    #[validate(mimes("png", "ico", "webp", "gif", "jpg"), max_kilobytes(512))]
    pub favicon: Option<UploadedFile>,
    #[serde(default)]
    pub remove_favicon: bool,
}

pub async fn edit() -> laravel::Result<Page> {
    let fonts: Vec<&str> = FONTS.iter().map(|(key, _)| *key).collect();

    Ok(inertia::render("Appearance/Edit", props! { accents => ACCENTS, fonts }))
}

pub async fn update(hub: Section<Hub>, Valid(form): Valid<AppearanceForm>) -> laravel::Result<Redirect> {
    let accent = form.accent.to_lowercase();
    let is_hex = accent.len() == 7 && accent.starts_with('#') && accent[1..].chars().all(|c| c.is_ascii_hexdigit());
    if !ACCENTS.contains(&accent.as_str()) && !is_hex {
        invalid!(accent => "Pick a preset or a colour like #1e90ff.");
    }

    let mut appearance = Appearance::current_or_create().await?;
    let dir = hub.data_dir().join("appearance");
    let mut background = appearance.background.clone();
    let mut favicon = appearance.favicon.clone();

    if form.remove_background || form.background.is_some() {
        remove(&dir, background.take()).await;
    }
    if let Some(file) = &form.background {
        background = Some(keep(&dir, "background", file).await?);
    }
    if form.remove_favicon || form.favicon.is_some() {
        remove(&dir, favicon.take()).await;
    }
    if let Some(file) = &form.favicon {
        favicon = Some(keep(&dir, "favicon", file).await?);
    }

    update!(appearance {
        panel_name: form.panel_name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()),
        theme: form.theme,
        accent: accent,
        radius: form.radius,
        font: form.font.trim().to_owned(),
        icon_style: form.icon_style,
        background_dim: form.background_dim,
        background: background,
        favicon: favicon,
    })
    .await?;
    inertia::flash("toast", "Appearance saved.")?;

    Ok(Redirect::back())
}

/// Stores an upload as `<stem>.<detected extension>`; the extension comes from the file's bytes.
async fn keep(dir: &std::path::Path, stem: &str, file: &UploadedFile) -> laravel::Result<String> {
    let extension = file
        .extension()
        .filter(|ext| *ext != "svg")
        .ok_or_else(|| laravel::Error::msg("That file type isn't supported."))?;
    let name = format!("{stem}.{extension}");
    tokio::fs::create_dir_all(dir).await?;
    tokio::fs::copy(file.path(), dir.join(&name)).await?;

    Ok(name)
}

async fn remove(dir: &std::path::Path, name: Option<String>) {
    if let Some(name) = name {
        let _ = tokio::fs::remove_file(dir.join(name)).await;
    }
}
