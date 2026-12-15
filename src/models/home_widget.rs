use laravel::db;
use serde::Serialize;

/// Columns and rows of the startpage grid; widgets snap to these fractions.
pub const COLUMNS: f64 = 48.0;
pub const ROWS: f64 = 32.0;

/// One tile on the startpage. Position and size are fractions of the page (0-1), snapped to the grid.
#[laravel::input]
#[derive(Clone, Debug, PartialEq, Serialize, db::Json)]
pub struct HomeWidget {
    /// Tells apart two widgets of the same kind; older layouts have none and use the kind.
    #[validate(max_length(40), regex(r"^[A-Za-z0-9_-]+$"))]
    pub id: Option<String>,
    #[validate(
        required,
        one_of(
            "search",
            "clock",
            "overview",
            "projects",
            "service_counts",
            "deploys",
            "status",
            "services",
            "deployments",
            "bookmarks",
            "machine",
            "servers",
            "notes",
            "panels"
        )
    )]
    pub kind: String,
    #[validate(required, between(0.0, 1.0))]
    pub x: f64,
    #[validate(required, between(0.0, 1.0))]
    pub y: f64,
    #[validate(required, between(0.0, 1.0))]
    pub w: f64,
    #[validate(required, between(0.0, 1.0))]
    pub h: f64,
    #[validate(one_of("card", "flat", "minimal"))]
    pub style: Option<String>,
    /// A locked widget keeps its place and size while customizing.
    pub lock: Option<bool>,
    /// What a search widget searches.
    #[validate(one_of("both", "panel", "web"))]
    pub scope: Option<String>,
    /// The web engine a search widget uses; unset means the account's search address from Settings.
    #[validate(one_of("google", "duckduckgo", "bing", "brave", "startpage"))]
    pub engine: Option<String>,
    /// Where a search widget's Images toggle searches; unset means Google Images.
    #[validate(one_of("google", "duckduckgo", "bing", "brave", "yandex"))]
    pub image_engine: Option<String>,
    /// Which bookmarks a bookmarks widget shows: links into this hub, other sites, or both.
    #[validate(one_of("both", "panel", "sites"))]
    pub source: Option<String>,
    /// How a bookmarks widget sets its groups apart: their names, or plain separators between them.
    #[validate(one_of("titles", "separators"))]
    pub groups: Option<String>,
    /// Off hides the widget's card, leaving only its content on the page. Unset means on.
    pub background: Option<bool>,
}

impl HomeWidget {
    pub fn defaults() -> Vec<Self> {
        vec![
            Self::at("search", 12, 1, 24, 2),
            Self::at("projects", 0, 4, 11, 8),
            Self::at("service_counts", 12, 4, 11, 8),
            Self::at("deploys", 24, 4, 11, 8),
            Self::at("status", 36, 4, 11, 8),
            Self::at("deployments", 0, 13, 28, 14),
            Self::at("bookmarks", 29, 13, 18, 14),
        ]
    }

    fn at(kind: &str, column: u8, row: u8, columns: u8, rows: u8) -> Self {
        Self {
            id: Some(kind.into()),
            kind: kind.into(),
            x: f64::from(column) / COLUMNS,
            y: f64::from(row) / ROWS,
            w: f64::from(columns) / COLUMNS,
            h: f64::from(rows) / ROWS,
            style: None,
            lock: None,
            scope: None,
            engine: None,
            image_engine: None,
            source: None,
            groups: None,
            background: None,
        }
    }

    /// Snaps to whole grid cells, at least one cell big and fully on the page.
    pub fn snapped(self) -> Self {
        let cells = |value: f64, count: f64| (value * count).round().clamp(0.0, count);
        let w = cells(self.w, COLUMNS).max(1.0);
        let h = cells(self.h, ROWS).max(1.0);
        let x = cells(self.x, COLUMNS).min(COLUMNS - w);
        let y = cells(self.y, ROWS).min(ROWS - h);
        Self {
            x: x / COLUMNS,
            y: y / ROWS,
            w: w / COLUMNS,
            h: h / ROWS,
            ..self
        }
    }

    /// The widget's own id, or its kind for layouts saved before widgets could repeat.
    pub fn key(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.kind)
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        const EPSILON: f64 = 1e-9;
        self.x + EPSILON < other.x + other.w
            && other.x + EPSILON < self.x + self.w
            && self.y + EPSILON < other.y + other.h
            && other.y + EPSILON < self.y + self.h
    }
}
