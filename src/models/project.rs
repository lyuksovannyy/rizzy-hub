use laravel::db::Json;
use laravel::model::{HasMany, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::Service;

/// A group of services, like a Dokploy project. Projects belong to the hub, not to one account.
#[model(route_key = "uuid", hooks)]
pub struct Project {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub name: String,
    #[default]
    pub tags: Json<Vec<String>>,
    /// What it is, in a line.
    pub summary: Option<String>,
    /// Drawn before the name: a hub icon, `brand:…` or a link (`support::icons`).
    pub icon: Option<String>,
    /// One of `support::looks::COLORS`.
    pub color: Option<String>,
    /// Whether new services start with backups on. Those that exist keep their own choice.
    #[default]
    pub backup_enabled: bool,
    /// `daily` or `weekly`. This and the next two are what a service follows unless it has its
    /// own; copied from `config::backups::DEFAULTS` when the project is made.
    #[default]
    pub backup_schedule: String,
    #[default]
    pub backup_hour: i64,
    #[default]
    pub backup_keep: i64,
    /// When the schedule or the hour last changed.
    #[serde(skip)]
    pub backup_planned_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[has_many]
    pub services: HasMany<Service>,
}

crate::models::public_id!(Project);

impl Project {
    pub const MAX_TAGS: usize = 8;

    /// Tags typed as "infra, Storage, infra": trimmed, deduplicated ignoring case, first spelling kept.
    pub fn parse_tags(input: &str) -> Vec<String> {
        let mut tags: Vec<String> = Vec::new();
        for tag in input.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            let tag: String = tag.chars().take(24).collect();
            if !tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                tags.push(tag);
            }
        }
        tags.truncate(Self::MAX_TAGS);
        tags
    }
}
