use laravel::db;
use serde::Serialize;

/// Columns and rows of the startpage grid; widgets snap to these fractions.
pub const COLUMNS: f64 = 24.0;
pub const ROWS: f64 = 24.0;

/// One tile on the startpage. Position and size are fractions of the page (0-1), snapped to the grid.
#[laravel::input]
#[derive(Clone, Debug, PartialEq, Serialize, db::Json)]
pub struct HomeWidget {
    #[validate(
        required,
        one_of(
            "search",
            "clock",
            "overview",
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
}

impl HomeWidget {
    pub fn defaults() -> Vec<Self> {
        vec![
            Self::at("search", 4, 1, 16, 3),
            Self::at("bookmarks", 2, 5, 20, 18),
        ]
    }

    fn at(kind: &str, column: u8, row: u8, columns: u8, rows: u8) -> Self {
        Self {
            kind: kind.into(),
            x: f64::from(column) / COLUMNS,
            y: f64::from(row) / ROWS,
            w: f64::from(columns) / COLUMNS,
            h: f64::from(rows) / ROWS,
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
            kind: self.kind,
            x: x / COLUMNS,
            y: y / ROWS,
            w: w / COLUMNS,
            h: h / ROWS,
        }
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        const EPSILON: f64 = 1e-9;
        self.x + EPSILON < other.x + other.w
            && other.x + EPSILON < self.x + self.w
            && self.y + EPSILON < other.y + other.h
            && other.y + EPSILON < self.y + self.h
    }
}
