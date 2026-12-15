use laravel::model::{create, model};
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::colors;

/// How the panel looks, for the whole hub. One row, created on first save.
#[model]
pub struct Appearance {
    #[serde(skip)]
    pub id: u64,
    pub panel_name: Option<String>,
    #[default]
    pub theme: String,
    #[default]
    pub accent: String,
    #[default]
    pub radius: String,
    #[default]
    pub font: String,
    #[default]
    pub icon_style: String,
    pub background: Option<String>,
    #[default]
    pub background_dim: i64,
    pub favicon: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

pub const ACCENTS: [&str; 6] = ["emerald", "sky", "violet", "rose", "amber", "zinc"];
pub const RADII: [(&str, &str); 4] = [
    ("none", "0rem"),
    ("small", "0.375rem"),
    ("medium", "0.5rem"),
    ("large", "1rem"),
];
pub const FONTS: [(&str, &str); 5] = [
    ("geist", "'Geist Variable', ui-sans-serif, system-ui, sans-serif"),
    ("system", "ui-sans-serif, system-ui, sans-serif"),
    (
        "rounded",
        "ui-rounded, 'SF Pro Rounded', 'Nunito', system-ui, sans-serif",
    ),
    ("serif", "ui-serif, Georgia, 'Times New Roman', serif"),
    (
        "mono",
        "ui-monospace, 'JetBrains Mono', SFMono-Regular, Menlo, monospace",
    ),
];
pub const VIDEO_EXTENSIONS: [&str; 2] = ["mp4", "webm"];

impl Appearance {
    /// The saved row, or the defaults when nothing was saved yet.
    pub async fn current() -> laravel::Result<Option<Self>> {
        Self::query().first().await
    }

    pub async fn current_or_create() -> laravel::Result<Self> {
        match Self::current().await? {
            Some(appearance) => Ok(appearance),
            None => create!(Appearance { theme: "system" }).await,
        }
    }

    pub fn background_is_video(&self) -> bool {
        self.background
            .as_deref()
            .and_then(|name| name.rsplit_once('.'))
            .is_some_and(|(_, ext)| VIDEO_EXTENSIONS.contains(&ext))
    }

    /// What every page gets, signed in or not.
    pub fn shared(appearance: Option<&Self>) -> Value {
        let Some(a) = appearance else {
            return json!({
                "panelName": null, "theme": "system", "accent": "emerald", "radius": "medium",
                "font": "geist", "iconStyle": "normal", "background": null, "favicon": null,
                "style": style_for("emerald", "medium", "geist"),
            });
        };
        let version = a.updated_at.as_second();

        json!({
            "panelName": a.panel_name,
            "theme": a.theme,
            "accent": a.accent,
            "radius": a.radius,
            "font": a.font,
            "iconStyle": a.icon_style,
            "background": a.background.as_ref().map(|_| json!({
                "url": format!("/appearance/background?v={version}"),
                "kind": if a.background_is_video() { "video" } else { "image" },
                "dim": a.background_dim.clamp(40, 90),
            })),
            "favicon": a.favicon.as_ref().map(|_| format!("/appearance/favicon?v={version}")),
            "style": a.inline_style(),
        })
    }

    /// CSS variables for <html style>, so the first paint already has them. Every value comes
    /// from a fixed table, from colour maths on a validated #rrggbb, or from a plain font name.
    pub fn inline_style(&self) -> String {
        style_for(&self.accent, &self.radius, &self.font)
    }
}

fn style_for(accent: &str, radius: &str, font: &str) -> String {
    let accent = colors::accent(accent);
    let mut style = format!(
        "--accent:{};--accent-contrast:{};--accent-ink-dark:{};--accent-ink-light:{};",
        accent.fill, accent.label, accent.ink_dark, accent.ink_light
    );
    if let Some((_, value)) = RADII.iter().find(|(key, _)| *key == radius) {
        style.push_str(&format!("--radius:{value};"));
    }
    match FONTS.iter().find(|(key, _)| *key == font) {
        Some((_, stack)) => style.push_str(&format!("--font-body:{stack};")),
        None => style.push_str(&format!("--font-body:'{font}', ui-sans-serif, system-ui, sans-serif;")),
    }
    style
}
