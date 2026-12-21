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
    /// Which bookmarks a bookmarks widget shows: links into this hub, other sites, or both.
    #[validate(one_of("both", "panel", "sites"))]
    pub source: Option<String>,
    /// How a bookmarks widget sets its groups apart: their names, or plain separators between them.
    #[validate(one_of("titles", "separators"))]
    pub groups: Option<String>,
    /// Off hides the widget's card, leaving only its content on the page. Unset means on.
    pub background: Option<bool>,
    /// Off hides the widget's own title. Unset means on.
    pub title: Option<bool>,
    /// What a clock says under the date: a greeting for the time of day, one of the person's
    /// own lines, or nothing.
    #[validate(one_of("time", "custom", "off"))]
    pub greeting: Option<String>,
    /// The person's own greetings, one per line; `{first_name}` and the like are filled in.
    #[validate(max_length(1000))]
    pub greetings: Option<String>,
    /// A clock's hours: the browser's habit, or forced.
    #[validate(one_of("auto", "12", "24"))]
    pub clock: Option<String>,
    pub seconds: Option<bool>,
    /// Off hides a clock's date. Unset means on.
    pub date: Option<bool>,
    /// How a servers widget orders its rows.
    #[validate(one_of("name", "recent", "oldest", "custom"))]
    pub sort: Option<String>,
    /// The person's own order for `custom`; servers it doesn't name come last.
    #[validate(max_items(500), each(uuid))]
    pub order: Option<Vec<String>>,
    /// What the widget keeps back: `hidden` is all its content while the session is locked.
    /// A servers widget can instead hide only its addresses, while locked (`addresses`) or
    /// always (`addresses_always`). Unset shows everything.
    #[validate(one_of("hidden", "addresses", "addresses_always"))]
    pub privacy: Option<String>,
    /// Off hid a servers widget's addresses before `privacy`; read as `addresses_always`.
    pub addresses: Option<bool>,
}

/// Widgets that show nothing of the hub or the person, so there is nothing to hide.
const NOTHING_TO_HIDE: &[&str] = &["search", "clock"];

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
            source: None,
            groups: None,
            background: None,
            title: None,
            greeting: None,
            greetings: None,
            clock: None,
            seconds: None,
            date: None,
            sort: None,
            order: None,
            privacy: None,
            addresses: None,
        }
    }

    /// Folds the old `addresses` switch into `privacy`, and drops a privacy the kind can't use.
    pub fn normalized(mut self) -> Self {
        if self.addresses == Some(false) && self.privacy.is_none() {
            self.privacy = Some("addresses_always".into());
        }
        self.addresses = None;

        let fits = match self.privacy.as_deref() {
            Some("hidden") => !NOTHING_TO_HIDE.contains(&self.kind.as_str()),
            Some(_) => self.kind == "servers",
            None => true,
        };
        if !fits {
            self.privacy = None;
        }
        self
    }

    pub fn hides_content(&self) -> bool {
        self.privacy.as_deref() == Some("hidden")
    }

    pub fn hides_addresses(&self) -> bool {
        matches!(self.privacy.as_deref(), Some("addresses" | "addresses_always"))
    }

    /// Whether a locked session may see what these kinds of widget show: yes, unless the
    /// layout has such widgets and hides every one of them. One visible widget shows it anyway.
    pub fn reveals(layout: &[Self], kinds: &[&str]) -> bool {
        let mut showing = layout.iter().filter(|w| kinds.contains(&w.kind.as_str())).peekable();

        showing.peek().is_none() || showing.any(|w| !w.hides_content())
    }

    /// Whether a locked session may see server addresses: some servers widget shows them.
    pub fn reveals_addresses(layout: &[Self]) -> bool {
        let mut servers = layout.iter().filter(|w| w.kind == "servers").peekable();

        servers.peek().is_none() || servers.any(|w| !w.hides_content() && !w.hides_addresses())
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
