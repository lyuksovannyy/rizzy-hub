//! Telling the hub's people that something needs them: a row for the bell, and a message to
//! every channel that wants to hear about it.
//!
//! No queue worker runs in production, so messages go out from whichever process noticed. A
//! channel gets ten seconds a message; what doesn't arrive is tried again, in order, with the
//! next message or by the scheduler.

use laravel::http::client::{self, PendingRequest, reqwest::redirect::Policy};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::stream::TryStreamExt;
use laravel::task;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::events::{OperationFinished, OperationKind, Outcome};
use crate::models::{ChannelSettings, Notification, NotificationChannel, NotificationDelivery};

const TIMEOUT_SECONDS: i64 = 10;
/// How much of a refusal is read: enough for the sentence that says why.
const LONGEST_ANSWER: usize = 2048;
/// The start of a secret that is taken for one. A shorter one says little and may be a word.
const SHORTEST_PIECE: usize = 4;
/// Tries again after 2, 4, 8... minutes, and then once an hour...
const LONGEST_WAIT_MINUTES: i64 = 60;
/// ...until nobody needs to be told any more. A channel that was off for weeks starts afresh.
const KEPT_HOURS: i64 = 24;
/// A message this late says when it is from: it may be over by now.
const LATE_MINUTES: i64 = 5;
/// A title fits the lock screen of a phone and the database's column.
const LONGEST_TITLE: usize = 200;
/// Telegram, Discord and ntfy refuse or mangle texts from 4096 on, and a message that is always
/// refused would hold up the ones after it.
const LONGEST_TEXT: usize = 1500;

/// What a notification is about, and what a channel can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A server that doesn't answer, or whose container engine doesn't.
    Servers,
    Disks,
    Containers,
    Certificates,
    /// Deploys and everything else done to a service or database on purpose, but backups.
    Deploys,
    Backups,
}

impl Kind {
    pub const ALL: [Self; 6] = [
        Self::Servers,
        Self::Disks,
        Self::Containers,
        Self::Certificates,
        Self::Deploys,
        Self::Backups,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub kind: Kind,
    /// One of `ui/Status`'s words.
    pub status: &'static str,
    pub title: String,
    pub body: Option<String>,
    pub path: Option<String>,
}

/// What to say about an operation, if anything: success is no news.
pub fn about_operation(event: &OperationFinished) -> Option<Message> {
    let (status, parting) = match event.outcome {
        Outcome::Succeeded | Outcome::Cancelled => return None,
        Outcome::Partial => ("partial", "finished, but"),
        Outcome::Failed => ("failed", "failed:"),
    };
    let what = event.kind.label();
    let (title, body) = match event.summary.split_once(&format!(": {what} {parting} ")) {
        Some((name, why)) => (
            match event.outcome {
                Outcome::Partial => format!("{name}: {what} left something out"),
                _ => format!("{name}: {what} failed"),
            },
            Some(why.to_owned()),
        ),
        None => (event.summary.clone(), None),
    };
    let (kind, page) = match event.kind {
        OperationKind::Deploy
        | OperationKind::Stop
        | OperationKind::Remove
        | OperationKind::Restore
        | OperationKind::Rollback => (Kind::Deploys, "/services"),
        OperationKind::DatabaseDeploy | OperationKind::DatabaseRemove | OperationKind::DatabaseRestore => {
            (Kind::Deploys, "/databases")
        }
        OperationKind::Backup | OperationKind::BackupUpload => (Kind::Backups, "/services"),
        OperationKind::DatabaseBackup => (Kind::Backups, "/databases"),
        OperationKind::HubBackup => (Kind::Backups, "/backups"),
    };

    Some(Message {
        kind,
        status,
        title,
        body,
        path: match event.subject {
            Some(uuid) => Some(format!("{page}/{uuid}")),
            None => Some(page.to_owned()),
        },
    })
}

/// Keeps the notification and sends it out. Fails only when it can't be kept: a channel that
/// doesn't take it says so on its own row.
pub async fn send(message: Message) -> laravel::Result<Notification> {
    let (notification, channels) = keep(message).await?;
    send_waiting(channels).await;

    Ok(notification)
}

/// Stores the notification and a delivery for every channel that wants it.
async fn keep(message: Message) -> laravel::Result<(Notification, Vec<NotificationChannel>)> {
    let title: String = without_logins(&message.title).chars().take(LONGEST_TITLE).collect();
    let notification = create!(Notification {
        kind: message.kind,
        status: message.status,
        title,
        body: message.body.as_deref().map(without_logins),
        path: message.path,
    })
    .await?;

    let mut channels = Vec::new();
    for channel in NotificationChannel::query().get().await? {
        if channel.wants(message.kind) {
            create!(NotificationDelivery {
                notification: &notification,
                notification_channel: &channel,
            })
            .await?;
            channels.push(channel);
        }
    }

    Ok((notification, channels))
}

/// Tries again what didn't arrive. For the scheduler. Each channel waits longer the more often
/// it failed, but not when there is something new to send: `send` tries at once.
pub async fn retry() -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let mut due = Vec::new();
    for channel in NotificationChannel::query()
        .filter(NotificationChannel::enabled.eq(true))
        .get()
        .await?
    {
        let oldest = oldest_waiting(&channel).await?;
        if oldest.is_some_and(|delivery| is_due(delivery.attempts, delivery.updated_at, now)) {
            due.push(channel);
        }
    }
    send_waiting(due).await;

    Ok(())
}

/// Empties the channels all at once, so a dead one holds nobody up.
async fn send_waiting(channels: Vec<NotificationChannel>) {
    let sending = task::map(channels, 8, async |channel| {
        if let Err(error) = empty(channel).await {
            laravel::report(error);
        }
        Ok::<_, laravel::Error>(())
    });
    if let Err(error) = sending.await {
        laravel::report(error);
    }
}

/// Sends what waits for a channel, the oldest first, until one doesn't arrive: a recovery must
/// not overtake the alert it ends.
async fn empty(mut channel: NotificationChannel) -> laravel::Result<()> {
    while let Some(mut delivery) = oldest_waiting(&channel).await? {
        // Another process has it, and goes on with the rest.
        if is_going_out(&delivery) || !claim(&mut delivery).await? {
            break;
        }
        let Some(notification) = Notification::find(delivery.notification_id).await? else {
            break;
        };
        match transmit(&mut channel, &Outgoing::from(&notification)).await {
            Ok(()) => {
                update!(delivery {
                    sent_at: Some(laravel::now().timestamp()),
                })
                .await?;
            }
            Err(error) => {
                update!(delivery { error: Some(error) }).await?;
                break;
            }
        }
    }

    Ok(())
}

async fn oldest_waiting(channel: &NotificationChannel) -> laravel::Result<Option<NotificationDelivery>> {
    let too_old = laravel::now().timestamp() - KEPT_HOURS.hours();

    NotificationDelivery::query()
        .filter(NotificationDelivery::notification_channel_id.eq(channel.id))
        .filter(NotificationDelivery::sent_at.is_null())
        .filter(NotificationDelivery::created_at.gt(too_old))
        .order_by(NotificationDelivery::id.asc())
        .first()
        .await
}

/// Counts the try before it is made, so that no two processes make the same one.
async fn claim(delivery: &mut NotificationDelivery) -> laravel::Result<bool> {
    let claimed = update!(NotificationDelivery::query()
        .filter(NotificationDelivery::id.eq(delivery.id))
        .filter(NotificationDelivery::attempts.eq(delivery.attempts))
        .filter(NotificationDelivery::sent_at.is_null())
    {
        attempts: delivery.attempts + 1,
        error: None::<String>,
    })
    .await?;
    if claimed == 0 {
        return Ok(false);
    }
    delivery.refresh().await?;

    Ok(true)
}

/// A try without an outcome, unless whoever made it is long gone.
fn is_going_out(delivery: &NotificationDelivery) -> bool {
    delivery.attempts > 0
        && delivery.error.is_none()
        && delivery.updated_at + (2 * TIMEOUT_SECONDS).seconds() > laravel::now().timestamp()
}

/// The first try happens at once, by whoever noticed; the wait covers one that is still going.
fn is_due(attempts: i64, last_try: Timestamp, now: Timestamp) -> bool {
    let minutes = 2_i64.pow(attempts.clamp(1, 6) as u32).min(LONGEST_WAIT_MINUTES);

    last_try + minutes.minutes() <= now
}

/// What a channel gets: a notification, or a test that is kept nowhere.
struct Outgoing {
    id: Uuid,
    kind: Kind,
    status: String,
    title: String,
    body: Option<String>,
    path: Option<String>,
    created_at: Timestamp,
    /// When it is from, for people, if it comes late.
    late: Option<String>,
}

impl From<&Notification> for Outgoing {
    fn from(notification: &Notification) -> Self {
        let is_late = notification.created_at + LATE_MINUTES.minutes() <= laravel::now().timestamp();
        Self {
            id: notification.uuid,
            kind: notification.kind,
            status: notification.status.clone(),
            title: notification.title.clone(),
            body: notification.body.clone(),
            path: notification.path.clone(),
            created_at: notification.created_at,
            late: is_late.then(|| {
                let tz = laravel::config().section::<Hub>().timezone();
                let at = notification.created_at.to_zoned_datetime(tz).strftime("%-d %B, %H:%M");
                format!("This is from {at}. The hub could not send it sooner.")
            }),
        }
    }
}

/// A message to one channel that isn't about anything, to see whether it arrives.
pub async fn test(channel: &mut NotificationChannel) -> Result<(), String> {
    let message = Outgoing {
        id: laravel::str::uuid7(),
        kind: Kind::Servers,
        status: "ok".into(),
        title: "Test message from the hub".into(),
        body: Some(format!("{} receives notifications.", channel.name)),
        path: Some("/notifications?tab=channels".into()),
        created_at: laravel::now().timestamp(),
        late: None,
    };

    transmit(channel, &message).await
}

/// Sends one message and notes on the channel how it went.
async fn transmit(channel: &mut NotificationChannel, message: &Outgoing) -> Result<(), String> {
    let outcome = match channel.target() {
        Some(settings) => post(&settings, message).await,
        None => Err("The stored address can't be decrypted, because APP_KEY has changed. Enter it again.".into()),
    };

    let noted = match &outcome {
        Ok(()) => {
            update!(channel {
                last_sent_at: Some(laravel::now().timestamp()),
                last_error: None::<String>,
            })
            .await
        }
        Err(error) => {
            update!(channel {
                last_error: Some(error.clone()),
            })
            .await
        }
    };
    if let Err(error) = noted {
        laravel::report(error);
    }

    outcome
}

async fn post(settings: &ChannelSettings, message: &Outgoing) -> Result<(), String> {
    let request = request(settings, message)
        .redact_url()
        .timeout(TIMEOUT_SECONDS.seconds())
        // Following one would repeat the message as a GET that says nothing, and look fine.
        .configure_transport(|transport| transport.redirect(Policy::none()));

    // The client's own timeout starts over with every chunk, so this one bounds the whole answer.
    match task::timeout(TIMEOUT_SECONDS.seconds(), answer(request)).await {
        Ok(Ok((200..=299, _))) => Ok(()),
        Ok(Ok((status @ 300..=399, _))) => Err(format!(
            "It answered {status}, a redirect, which the hub doesn't follow. Use the final address."
        )),
        Ok(Ok((status, body))) => Err(match reason(&body, settings) {
            Some(reason) => format!("It answered {status}: {reason}"),
            None => format!("It answered {status}."),
        }),
        Ok(Err(client::Error::Connection(error))) if error.is_timeout() => Err(too_slow()),
        Ok(Err(client::Error::Connection(_))) => {
            Err("The hub could not connect. Check the address, and that the hub can reach it.".into())
        }
        Ok(Err(_)) => Err("The hub could not send the message.".into()),
        Err(_) => Err(too_slow()),
    }
}

fn too_slow() -> String {
    format!("No answer within {TIMEOUT_SECONDS} seconds.")
}

async fn answer(request: PendingRequest) -> Result<(u16, Vec<u8>), client::Error> {
    let response = request.stream().await?;
    let status = response.status().as_u16();

    let mut body = Vec::new();
    let mut chunks = response.chunks();
    while body.len() < LONGEST_ANSWER {
        let Some(chunk) = chunks.try_next().await? else { break };
        body.extend_from_slice(&chunk);
    }
    body.truncate(LONGEST_ANSWER);

    Ok((status, body))
}

fn request(settings: &ChannelSettings, outgoing: &Outgoing) -> PendingRequest {
    let Outgoing {
        status, title, body, ..
    } = outgoing;
    let start: Option<String> = body.as_ref().map(|body| body.chars().take(LONGEST_TEXT).collect());
    let body = [start.as_deref(), outgoing.late.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
    let url = outgoing
        .path
        .as_deref()
        .map(|path| format!("{}{path}", laravel::config().app.url.trim_end_matches('/')));
    let urgency = Urgency::of(status);

    match settings {
        ChannelSettings::Ntfy { server, topic, token } => {
            let mut message = json!({
                "topic": topic,
                "title": title,
                "message": if body.is_empty() { title } else { &body },
                "priority": match urgency { Urgency::Now => 4, Urgency::Soon => 3, Urgency::Over => 2 },
                "tags": [match urgency { Urgency::Over => "white_check_mark", _ => "warning" }],
            });
            if let Some(url) = url {
                message["click"] = url.into();
            }
            authorized(client::post(server.as_str()), token.as_deref()).json(message)
        }
        ChannelSettings::Telegram {
            bot_token,
            chat_id,
            thread_id,
        } => {
            let lines = [Some(title.as_str()), Some(body.as_str()), url.as_deref()];
            let text = lines
                .into_iter()
                .flatten()
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            let mut message = json!({
                "chat_id": chat_id,
                "text": text,
                "link_preview_options": { "is_disabled": true },
                "disable_notification": urgency == Urgency::Over,
            });
            if let Some(thread_id) = thread_id {
                message["message_thread_id"] = (*thread_id).into();
            }
            client::post(format!("https://api.telegram.org/bot{bot_token}/sendMessage")).json(message)
        }
        ChannelSettings::Discord { url: webhook } => {
            let mut embed = json!({
                "title": title,
                "description": body,
                "color": match urgency { Urgency::Now => 0xd9_3a_3a, Urgency::Soon => 0xd9_8a_1e, Urgency::Over => 0x2f_9e_5b },
            });
            if let Some(url) = url {
                embed["url"] = url.into();
            }
            client::post(webhook.as_str()).json(json!({ "embeds": [embed], "allowed_mentions": { "parse": [] } }))
        }
        ChannelSettings::Webhook { url: webhook, token } => {
            authorized(client::post(webhook.as_str()), token.as_deref()).json(json!({
                "id": outgoing.id,
                "kind": outgoing.kind,
                "status": status,
                "title": title,
                "body": outgoing.body,
                "url": url,
                "created_at": outgoing.created_at,
            }))
        }
    }
}

fn authorized(request: PendingRequest, token: Option<&str>) -> PendingRequest {
    match token {
        Some(token) => request.token(token),
        None => request,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Urgency {
    /// Broken.
    Now,
    /// Works, but someone must look.
    Soon,
    /// It is over.
    Over,
}

impl Urgency {
    fn of(status: &str) -> Self {
        match status {
            "failed" | "unreachable" | "expired" => Self::Now,
            "ok" | "running" | "connected" | "valid" => Self::Over,
            _ => Self::Soon,
        }
    }
}

/// Why it was refused: Telegram's `description`, ntfy's `error`, Discord's `message`, or the
/// start of whatever text came back. A page of HTML says nothing. Secrets are taken out while the
/// text is still whole: half of one would not be recognized.
fn reason(body: &[u8], settings: &ChannelSettings) -> Option<String> {
    let text = String::from_utf8_lossy(body);
    let answer: Value = serde_json::from_str(&text).unwrap_or_default();
    let named = ["description", "error", "message"]
        .iter()
        .find_map(|key| answer[*key].as_str());
    let reason = match named {
        Some(reason) => reason,
        None if text.trim_start().starts_with('<') => return None,
        None => &text,
    };
    let line = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    let line: String = without_secrets(&line, settings).chars().take(200).collect();

    (!line.is_empty()).then_some(line)
}

fn without_secrets(text: &str, settings: &ChannelSettings) -> String {
    let secrets: Vec<_> = settings
        .secrets()
        .into_iter()
        .filter(|secret| !secret.is_empty())
        .collect();
    let mut text = secrets
        .iter()
        .fold(text.to_owned(), |text, secret| text.replace(secret, "[hidden]"));

    // The answer is only read up to a limit, which can fall inside a secret.
    let kept = text.trim_end_matches(char::REPLACEMENT_CHARACTER).len();
    text.truncate(kept);
    let cut = secrets
        .iter()
        .flat_map(|secret| (SHORTEST_PIECE..secret.len()).filter_map(|end| secret.get(..end)))
        .filter(|piece| text.ends_with(piece))
        .map(str::len)
        .max();
    if let Some(cut) = cut {
        text.truncate(text.len() - cut);
        text.push_str("[hidden]");
    }

    text
}

/// A tool's error can repeat the address it was given, login included. These lines go to other
/// companies' servers.
fn without_logins(text: &str) -> String {
    let words = text.split(' ').map(|word| {
        let Some((scheme, rest)) = word.split_once("://") else {
            return word.to_owned();
        };
        let authority = rest.split(['/', '?']).next().unwrap_or_default();
        match authority.rfind('@') {
            Some(at) => format!("{scheme}://{}", &rest[at + 1..]),
            None => word.to_owned(),
        }
    });

    words.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retry_waits_longer_each_time() {
        let at = |minutes: i64| Timestamp::from_second(1_800_000_000 + minutes * 60).unwrap();

        assert!(!is_due(0, at(0), at(1)));
        assert!(is_due(0, at(0), at(2)));
        assert!(!is_due(3, at(0), at(7)));
        assert!(is_due(3, at(0), at(8)));
        assert!(!is_due(9, at(0), at(59)));
        assert!(is_due(9, at(0), at(60)));
    }

    #[test]
    fn a_refusal_is_told_in_its_own_words_without_secrets() {
        let settings = ChannelSettings::Telegram {
            bot_token: "123:abc".into(),
            chat_id: "7".into(),
            thread_id: None,
        };

        assert_eq!(
            reason(
                br#"{"ok":false,"description":"Bad Request:\nchat not found"}"#,
                &settings
            )
            .as_deref(),
            Some("Bad Request: chat not found")
        );
        assert_eq!(reason(b"<html>nope</html>", &settings), None);
        assert_eq!(reason(b"", &settings), None);
        assert_eq!(
            without_secrets("no bot 123:abc here", &settings),
            "no bot [hidden] here"
        );

        let settings = ChannelSettings::Webhook {
            url: "http://n8n.lan/webhook/4f1c9a77/in?key=abcdef12".into(),
            token: None,
        };
        assert_eq!(
            without_secrets("The webhook 4f1c9a77 with key abcdef12 is not active", &settings),
            "The webhook [hidden] with key [hidden] is not active"
        );
    }

    #[test]
    fn a_secret_across_a_limit_is_not_kept_in_part() {
        let token = "tk_0123456789abcdefghijklmnopqrstuvwxyz";
        let settings = ChannelSettings::Webhook {
            url: "http://n8n.lan/in".into(),
            token: Some(token.into()),
        };

        let long = format!("{} {token} is not known here", "x".repeat(180));
        let told = reason(long.as_bytes(), &settings).unwrap();
        assert!(told.ends_with(" [hidden] is not kno"), "{told}");

        let cut = format!("nobody knows {}", &token[..20]);
        assert_eq!(reason(cut.as_bytes(), &settings).unwrap(), "nobody knows [hidden]");
        assert_eq!(reason(b"no such token", &settings).unwrap(), "no such token");
    }

    #[test]
    fn logins_are_taken_out_of_addresses() {
        assert_eq!(
            without_logins("fatal: https://me:t0ken@git.lan/a.git not found, mail a@b.c"),
            "fatal: https://git.lan/a.git not found, mail a@b.c"
        );
        assert_eq!(without_logins("see http://a.lan/@me now"), "see http://a.lan/@me now");
    }
}
