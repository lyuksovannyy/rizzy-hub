mod agent_instance;
mod app_install;
pub mod appearance;
mod authentik_setup;
mod backup;
mod bookmark;
mod certificate;
mod database;
mod deployment;
mod dns_provider;
mod domain_middleware;
mod git_provider;
mod health_problem;
mod home_widget;
mod image_update;
mod maintenance;
mod managed_dns_record;
mod middleware;
mod notification;
mod notification_channel;
mod outpost;
mod panel;
mod passkey;
mod project;
mod proxy;
mod s3_destination;
mod server;
mod server_sample;
mod service;
mod service_domain;
mod service_file;
mod sso_identity;
mod sso_provider;
mod sso_wiring;
mod user;

pub use agent_instance::AgentInstance;
pub use app_install::{AppInstall, InstallRole};
pub use appearance::Appearance;
pub use authentik_setup::{AuthentikSetup, PendingAdmin, SetupState};
pub use backup::{Backup, BackupCopy, BackupRemoval, DatabaseBackup, Held, HubBackup, RecoveryKey};
pub use bookmark::Bookmark;
pub use certificate::Certificate;
pub use database::{Database, Endpoint};
pub use deployment::{Deployment, ImageChange};
pub use dns_provider::DnsProvider;
pub use domain_middleware::DomainMiddleware;
pub use git_provider::GitProvider;
pub use health_problem::HealthProblem;
pub use home_widget::HomeWidget;
pub use image_update::{ImageUpdate, RolledBack};
pub use maintenance::Maintenance;
pub use managed_dns_record::ManagedDnsRecord;
pub use middleware::Middleware;
pub use notification::{Notification, NotificationDelivery};
pub use notification_channel::{ChannelKind, ChannelSettings, NotificationChannel};
pub use outpost::{Outpost, OutpostRemoval, OutpostState};
pub use panel::Panel;
pub use passkey::Passkey;
pub use project::Project;
pub use proxy::{Asked, HeldPorts, Proxy, ToldGuard, ToldGuards};
pub use s3_destination::{S3Destination, endpoint_host};
pub use server::Server;
pub use server_sample::ServerSample;
pub use service::{Service, parse_env};
pub use service_domain::ServiceDomain;
pub use service_file::ServiceFile;
pub use sso_identity::SsoIdentity;
pub use sso_provider::{ClientSecret, SsoProvider};
pub use sso_wiring::{SsoWiring, WiringState};
pub use user::{User, UserFactory};

/// Gives a model routed by `uuid` a fresh one on create. Pages and URLs only ever see the
/// `uuid`; the numeric `id` stays for keys and joins.
macro_rules! public_id {
    ($model:ident) => {
        impl $model {
            /// The row a form or query string names by its `uuid`, if any.
            pub async fn by_uuid(value: &str) -> laravel::Result<Option<Self>> {
                let Ok(uuid) = value.parse::<laravel::str::Uuid>() else {
                    return Ok(None);
                };
                Self::query().filter(Self::uuid.eq(uuid)).first().await
            }
        }

        impl laravel::model::Hooks for $model {
            async fn creating(draft: &mut laravel::model::Draft<Self>) -> laravel::Result<()> {
                if draft.get($model::uuid).is_none() {
                    draft.set($model::uuid, laravel::str::uuid7());
                }

                Ok(())
            }
        }
    };
}
pub(crate) use public_id;
