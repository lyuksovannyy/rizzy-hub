use laravel::model::{create, model};
use laravel::time::Timestamp;
use serde_json::{Value, json};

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
    ("medium", "0.625rem"),
    ("large", "1rem"),
];
pub const FONTS: [(&str, &str); 4] = [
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
            None => create!(Appearance {}).await,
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
                "panelName": null, "theme": "dark", "accent": "emerald", "radius": "medium",
                "font": "system", "iconStyle": "normal", "background": null, "favicon": null,
                "style": "",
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
                "dim": a.background_dim,
            })),
            "favicon": a.favicon.as_ref().map(|_| format!("/appearance/favicon?v={version}")),
            "style": a.inline_style(),
        })
    }

    /// CSS variables for <html style>, so the first paint already has them. Every value comes
    /// from a fixed table or was validated as #rrggbb or a plain font name on save.
    pub fn inline_style(&self) -> String {
        let mut style = String::new();
        if self.accent.starts_with('#') {
            style.push_str(&format!(
                "--accent:{};--accent-contrast:{};",
                self.accent,
                contrast_for(&self.accent)
            ));
        }
        if let Some((_, value)) = RADII.iter().find(|(key, _)| *key == self.radius) {
            style.push_str(&format!("--radius:{value};"));
        }
        match FONTS.iter().find(|(key, _)| *key == self.font) {
            Some((_, stack)) => style.push_str(&format!("--font-body:{stack};")),
            None => style.push_str(&format!(
                "--font-body:'{}', ui-sans-serif, system-ui, sans-serif;",
                self.font
            )),
        }
        style
    }
}

/// Dark text on light accents, white on dark ones (relative luminance).
fn contrast_for(hex: &str) -> &'static str {
    let channel = |i: usize| u8::from_str_radix(hex.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0) as f64 / 255.0;
    let luminance = 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
    if luminance > 0.6 { "#18181b" } else { "#ffffff" }
}
