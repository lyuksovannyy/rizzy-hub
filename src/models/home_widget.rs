use laravel::db;
use serde::Serialize;

/// One tile on the startpage: what it shows and how wide it is.
#[laravel::input]
#[derive(Clone, Debug, PartialEq, Serialize, db::Json)]
pub struct HomeWidget {
    #[validate(
        required,
        one_of("search", "clock", "services", "bookmarks", "machine", "servers", "notes", "panels")
    )]
    pub kind: String,
    #[validate(required, one_of("small", "medium", "large"))]
    pub size: String,
}

impl HomeWidget {
    pub fn defaults() -> Vec<Self> {
        [
            ("search", "large"),
            ("services", "large"),
            ("bookmarks", "large"),
            ("machine", "small"),
            ("servers", "medium"),
            ("panels", "large"),
        ]
        .into_iter()
        .map(|(kind, size)| Self {
            kind: kind.into(),
            size: size.into(),
        })
        .collect()
    }
}
