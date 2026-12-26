//! The history of dumps kept as one file: a managed database's and the hub's own. Two tables with
//! the same columns, shown by the same list.

use laravel::db::{self, Builder, Condition, Expr, col};
use laravel::model::Model;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use serde_json::{Value, json};

use crate::http::handlers::operation_logs::{failed_with, failure, reason};
use crate::models::S3Destination;
use crate::support::lists::{ListQuery, Paged, day_of};

#[derive(db::FromRow)]
struct Row {
    uuid: Uuid,
    trigger: String,
    status: String,
    key: String,
    size_bytes: i64,
    stored_on: Option<String>,
    missed: Option<String>,
    failure: Option<String>,
    created_at: Timestamp,
    finished_at: Option<Timestamp>,
}

/// One page of `backups`, which are rows of `table`, without their logs.
pub async fn page<M: Model>(
    asked: &ListQuery,
    id: &'static str,
    table: &'static str,
    backups: Builder<M>,
    tz: &TimeZone,
) -> laravel::Result<Paged<Value>> {
    let column = |name: &str| col(format!("{table}.{name}"));
    let page = asked
        .list(id, backups)
        .search(|word| column("stored_on").contains(word) | column("missed").contains(word) | failed_with(table, word))
        .multi("status", |status| {
            Some(match status {
                "partial" => column("status").eq("succeeded") & column("missed").is_not_null(),
                "succeeded" => column("status").eq("succeeded") & column("missed").is_null(),
                _ => column("status").eq(status),
            })
        })
        .multi("trigger", |trigger| Some(column("trigger").eq(trigger)))
        .multi("destinations", |name| Some(has_line(&column("stored_on"), name)))
        .date("created", column("created_at"), tz)
        .sortable("created", column("created_at"))
        .sortable("size", column("size_bytes"))
        .group_by_day("day", column("created_at"), tz)
        .initially("-created", None)
        .rows::<Row>(
            column("id"),
            (
                column("uuid"),
                column("trigger"),
                column("status"),
                column("key"),
                column("size_bytes"),
                column("stored_on"),
                column("missed"),
                failure(table).alias("failure"),
                column("created_at"),
                column("finished_at"),
            ),
        )
        .await?;

    Ok(page.map(|row| {
        let partial = row.status == "succeeded" && row.missed.is_some();
        json!({
            "uuid": row.uuid,
            "trigger": row.trigger,
            "status": if partial { "partial" } else { &row.status },
            "reason": reason(row.failure.as_deref()),
            "key": row.key,
            "size_bytes": row.size_bytes,
            "stored_on": row.stored_on.as_deref().unwrap_or_default().lines().collect::<Vec<_>>(),
            "missed": row.missed.as_deref().unwrap_or_default().lines().collect::<Vec<_>>(),
            "created_at": row.created_at,
            "finished_at": row.finished_at,
            "day": day_of(row.created_at, tz),
        })
    }))
}

/// Whether one of the text's lines is exactly this.
fn has_line(text: &Expr, line: &str) -> Condition {
    text.clone().eq(line)
        | text.clone().starts_with(format!("{line}\n"))
        | text.clone().ends_with(format!("\n{line}"))
        | text.clone().contains(format!("\n{line}\n"))
}

/// The destinations a history can be filtered by.
pub async fn destination_names() -> laravel::Result<Vec<String>> {
    Ok(S3Destination::by_priority()
        .await?
        .into_iter()
        .map(|d| d.name)
        .collect())
}
