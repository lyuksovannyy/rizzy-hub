use std::collections::BTreeMap;

use hub_ops::Stack;
use laravel::crypt::Encrypted;
use laravel::db::Json;
use laravel::model::{BelongsTo, HasMany, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use sha2::{Digest, Sha256};

use crate::models::{Backup, Deployment, GitProvider, Project, Server};
use crate::support::git::{Origin, Source};

/// One Compose file deployed as a unit on one machine.
#[model(route_key = "uuid", hooks)]
pub struct Service {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub project_id: u64,
    pub server_id: Option<u64>,
    pub name: String,
    /// Prefix of every container, volume and network the service owns on its machine.
    pub app_name: String,
    pub compose: String,
    #[serde(skip)]
    pub env: Option<Encrypted<String>>,
    #[default]
    pub status: String,
    /// Whether it is backed up by itself. This and the other backup columns are read by
    /// `support::backup_plans` and nothing else, because the project may decide.
    #[default]
    #[serde(skip)]
    pub backup_enabled: bool,
    /// Schedule, hour and number to keep come from the project.
    #[default]
    #[serde(skip)]
    pub backup_inherits: bool,
    #[serde(skip)]
    pub backup_enabled_at: Option<Timestamp>,
    /// When the schedule or the hour that counts for it last changed here, on the service.
    #[serde(skip)]
    pub backup_planned_at: Option<Timestamp>,
    /// `daily` or `weekly`.
    #[default]
    #[serde(skip)]
    pub backup_schedule: String,
    /// How many good backups to keep; older ones are deleted from every destination.
    #[default]
    #[serde(skip)]
    pub backup_keep: i64,
    /// Set when the Compose file comes from a repository: every deploy fetches it again.
    pub git_provider_id: Option<u64>,
    /// `owner/name`.
    pub repository: Option<String>,
    /// The address of a public repository, read without an account. Never together with
    /// `git_provider_id`.
    pub git_url: Option<String>,
    pub branch: Option<String>,
    pub compose_path: Option<String>,
    /// The commit the stored Compose file was read from.
    pub commit: Option<String>,
    /// The Compose file as the repository has it. `compose` is the text in force, which may
    /// override it.
    #[serde(skip)]
    pub repository_compose: Option<String>,
    /// Signs push webhooks. Shown on the service page so it can be pasted into the provider.
    #[serde(skip)]
    pub webhook_secret: Option<Encrypted<String>>,
    /// The hour of the night (in the hub's timezone) scheduled backups start.
    #[default]
    #[serde(skip)]
    pub backup_hour: i64,
    /// `<project>-<service>-<hash>.internal`, chosen once so renames never break it.
    pub internal_host: Option<String>,
    /// The Authentik install this app signs in through.
    #[serde(skip)]
    pub authentik_id: Option<u64>,
    /// Compose services running a database that the user stopped managing.
    #[default]
    pub unmanaged_databases: Json<Vec<String>>,
    /// What it is, in a line.
    pub summary: Option<String>,
    /// Drawn before the name: a hub icon, `brand:…` or a link (`support::icons`).
    pub icon: Option<String>,
    /// One of `support::looks::COLORS`.
    pub color: Option<String>,
    /// When the first good deploy after its last Stop or restore ended, once `rollbacks::trim`
    /// deletes the deployments that say so.
    #[serde(skip)]
    pub running_since: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub project: BelongsTo<Project>,
    #[belongs_to]
    pub server: BelongsTo<Option<Server>>,
    #[belongs_to]
    pub git_provider: BelongsTo<Option<GitProvider>>,
    #[has_many]
    pub deployments: HasMany<Deployment>,
    #[has_many]
    pub backups: HasMany<Backup>,
}

/// Whether a new service is backed up, and the settings of its own it starts from: a copy of its
/// project's, which count once it stops following that.
pub struct NewBackups {
    pub backup_enabled: bool,
    pub backup_enabled_at: Option<Timestamp>,
    pub backup_schedule: String,
    pub backup_hour: i64,
    pub backup_keep: i64,
}

impl Service {
    /// What a service made in `project` starts with. Everybody who makes one asks here.
    pub fn backups_for(project: &Project) -> NewBackups {
        NewBackups {
            backup_enabled: project.backup_enabled,
            backup_enabled_at: project.backup_enabled.then(|| laravel::now().timestamp()),
            backup_schedule: project.backup_schedule.clone(),
            backup_hour: project.backup_hour,
            backup_keep: project.backup_keep,
        }
    }

    pub fn app_name_for(name: &str) -> String {
        let slug: String = name
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let slug = slug.trim_matches('-');
        let slug = if slug.is_empty() { "app" } else { slug };
        let slug: String = slug.chars().take(40).collect();

        format!(
            "{}-{}",
            slug.trim_end_matches('-'),
            laravel::str::random(6).to_ascii_lowercase()
        )
    }

    /// Where the Compose file comes from, when it comes from a repository.
    pub fn source(&self) -> Option<Source> {
        let origin = match (&self.git_url, &self.repository) {
            (Some(url), _) => Origin::Url(url.clone()),
            (None, Some(repository)) => Origin::Account {
                provider_id: self.git_provider_id,
                repository: repository.clone(),
            },
            (None, None) => return None,
        };

        Some(Source {
            origin,
            branch: self.branch.clone()?,
            path: self.compose_path.clone()?,
        })
    }

    /// Marks the saved Compose file, so a save can tell whether it was edited from this one.
    pub fn compose_version(&self) -> String {
        hex::encode(Sha256::digest(&self.compose))
    }

    /// Created, and still without a Compose file: nothing to deploy, and nothing wrong with it.
    pub fn is_blank(&self) -> bool {
        self.compose.trim().is_empty()
    }

    pub fn variables(&self) -> BTreeMap<String, String> {
        parse_env(self.env.as_deref().map(String::as_str).unwrap_or_default())
    }

    pub fn stack(&self) -> hub_ops::Result<Stack> {
        Stack::parse(&self.app_name, &self.compose, &self.variables())
    }
}

/// `KEY=value` lines, as in a `.env` file. Blank lines and `#` comments are skipped.
pub fn parse_env(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| {
            let value = value.trim();
            let unquoted = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(value);
            (key.trim().to_owned(), unquoted.to_owned())
        })
        .collect()
}

crate::models::public_id!(Service);
