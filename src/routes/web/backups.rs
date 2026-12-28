//! Service, database and hub backups, and the S3 storage they go to.

use laravel::http::middleware::{LimitBody, Timeout};
use laravel::prelude::*;

use crate::http::handlers::{
    backup_comparisons, backup_downloads, backup_restores, backup_retries, backup_uploads, database_backup_schedules,
    database_backups, database_restores, hub_backups, operation_logs, project_backup_settings, recovery_keys,
    recovery_sheets, s3_destination_checks, s3_destination_priorities, s3_destinations, service_backup_schedules,
    service_backups,
};

pub fn routes(route: &mut Router) {
    route.post("/services/{service}/backups", service_backups::store);
    route.put("/services/{service}/backup-schedule", service_backup_schedules::update);
    route.put("/projects/{project}/backup-settings", project_backup_settings::update);
    route.delete("/backups/{backup}", service_backups::destroy);
    route.get("/backups/{backup}/comparison", backup_comparisons::show);
    route.get("/backups/{backup}/download", backup_downloads::show);
    route.get("/backups/{backup}/dumps/{file}", backup_downloads::dump);
    route.post("/backups/{backup}/restores", backup_restores::store);
    route.post("/backups/{backup}/retries", backup_retries::store);
    // A storage that says nothing is given 30 seconds.
    route
        .post("/services/{service}/backup-uploads", backup_uploads::store)
        .middleware(Timeout::after(1.minutes()));
    route.get("/backup-uploads/{upload}", backup_uploads::show);
    route
        .put("/backup-uploads/{upload}/parts", backup_uploads::update)
        .middleware(LimitBody::megabytes(9))
        .middleware(Timeout::none());
    route.post("/backup-uploads/{upload}/completions", backup_uploads::complete);
    route.delete("/backup-uploads/{upload}", backup_uploads::destroy);
    route.get("/backups/{backup}/log", operation_logs::backup);
    route.post("/databases/{database}/backups", database_backups::store);
    route.put(
        "/databases/{database}/backup-schedule",
        database_backup_schedules::update,
    );
    route.post("/database-backups/{database_backup}/restores", database_restores::store);
    route.get(
        "/database-backups/{database_backup}/log",
        operation_logs::database_backup,
    );
    route.get(
        "/database-backups/{database_backup}/download",
        backup_downloads::database,
    );
    route.get("/hub-backups/{hub_backup}/download", backup_downloads::hub);
    route.get("/hub-backups/{hub_backup}/log", operation_logs::hub_backup);
    route.get("/backups", hub_backups::index);
    route.post("/backups", hub_backups::store);
    route.post("/backups/recovery-key", recovery_keys::store);
    route.get("/backups/restore-sheet", recovery_sheets::show);
    route.get("/s3", s3_destinations::index);
    route.post("/s3", s3_destinations::store);
    route.put("/s3/{s3_destination}", s3_destinations::update);
    route.delete("/s3/{s3_destination}", s3_destinations::destroy);
    route.post("/s3/{s3_destination}/checks", s3_destination_checks::store);
    route.put("/s3/{s3_destination}/priority", s3_destination_priorities::update);
}
