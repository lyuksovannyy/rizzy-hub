use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::http::handlers::notification_channels;
use crate::models::{Notification, NotificationChannel, NotificationDelivery, User};
use crate::support::lists;

/// The most the bell's own list shows.
const IN_BELL: u64 = 5;

/// Everything kept, newest first: `Notification::prune` bounds it.
pub async fn index(hub: Section<Hub>, Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let kept = Notification::query()
        .order_by(Notification::id.desc())
        .with(Notification::deliveries)
        .get()
        .await?;
    let channels: HashMap<u64, String> = NotificationChannel::query()
        .get()
        .await?
        .into_iter()
        .map(|channel| (channel.id, channel.name))
        .collect();
    let read = user.notifications_read.unwrap_or(0);
    let tz = hub.timezone();
    let notifications: Vec<_> = kept
        .iter()
        .map(|notification| {
            let deliveries: Vec<_> = notification
                .deliveries
                .iter()
                .map(|delivery| describe(delivery, &channels))
                .collect();
            let mut row = summary(notification, read);
            row["day"] = lists::day_of(notification.created_at, &tz).into();
            row["deliveries"] = deliveries.into();
            row
        })
        .collect();

    Ok(inertia::render(
        "Notifications/Index",
        props! { notifications, keptDays => Notification::KEPT_DAYS, channels => notification_channels::rows().await? },
    ))
}

/// What the bell shows. Asked by every open page about once a minute.
pub async fn recent(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    let read = user.notifications_read.unwrap_or(0);
    let unread = Notification::query().filter(Notification::id.gt(read)).count().await?;
    let latest = Notification::query()
        .order_by(Notification::id.desc())
        .limit(IN_BELL)
        .get()
        .await?;

    Ok(Json(json!({
        "unread": unread,
        "latest": latest.iter().map(|notification| summary(notification, read)).collect::<Vec<_>>(),
    })))
}

fn summary(notification: &Notification, read: u64) -> Value {
    json!({
        "uuid": notification.uuid,
        "kind": notification.kind,
        "status": notification.status,
        "title": notification.title,
        "body": notification.body,
        "path": notification.path,
        "created_at": notification.created_at,
        "unread": notification.id > read,
    })
}

fn describe(delivery: &NotificationDelivery, channels: &HashMap<u64, String>) -> Value {
    json!({
        "channel": channels.get(&delivery.notification_channel_id),
        "sent_at": delivery.sent_at,
        "attempts": delivery.attempts,
        "error": delivery.error,
    })
}
