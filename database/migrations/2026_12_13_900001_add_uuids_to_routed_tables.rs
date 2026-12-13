use laravel::db::Transaction;

use crate::support::public_ids;

const TABLES: [&str; 14] = [
    "servers",
    "projects",
    "services",
    "databases",
    "backups",
    "database_backups",
    "service_domains",
    "proxies",
    "s3_destinations",
    "git_providers",
    "dns_providers",
    "bookmarks",
    "panels",
    "passkeys",
];

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for table in TABLES {
        public_ids::add(tx, table).await?;
    }

    Ok(())
}
