use laravel::db::Json;
use laravel::model::model;
use laravel::prelude::Enum;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::ClientSecret;
use crate::support::notifications::Kind;

/// A place outside the hub that notifications are sent to.
#[model(route_key = "uuid", hooks)]
pub struct NotificationChannel {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub name: String,
    pub kind: ChannelKind,
    /// `ChannelSettings` as JSON. All of it is secret: a webhook's address is its password.
    #[serde(skip)]
    pub settings: ClientSecret,
    /// The part of the address that may be shown.
    pub address: String,
    /// What it wants to hear about.
    pub events: Json<Vec<Kind>>,
    #[default]
    pub enabled: bool,
    pub last_sent_at: Option<Timestamp>,
    /// Why the last message did not arrive; cleared by the next one that does.
    pub last_error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    Ntfy,
    Telegram,
    Discord,
    Webhook,
}

/// Where a channel's messages go, and what opens it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChannelSettings {
    Ntfy {
        server: String,
        topic: String,
        token: Option<String>,
    },
    Telegram {
        bot_token: String,
        chat_id: String,
        /// A topic of a group with topics.
        thread_id: Option<i64>,
    },
    Discord {
        url: String,
    },
    Webhook {
        url: String,
        token: Option<String>,
    },
}

crate::models::public_id!(NotificationChannel);

impl NotificationChannel {
    /// `None` when no key the hub has opens them any more.
    pub fn target(&self) -> Option<ChannelSettings> {
        serde_json::from_str(&self.settings.reveal()?).ok()
    }

    pub fn wants(&self, kind: Kind) -> bool {
        self.enabled && self.events.0.contains(&kind)
    }
}

impl ChannelSettings {
    /// The host, or Telegram's chat: enough to tell two channels apart, not enough to use one.
    pub fn address(&self) -> String {
        match self {
            Self::Ntfy { server: url, .. } | Self::Discord { url } | Self::Webhook { url, .. } => url::Url::parse(url)
                .ok()
                .and_then(|url| {
                    let host = url.host_str()?.to_owned();
                    Some(url.port().map_or(host.clone(), |port| format!("{host}:{port}")))
                })
                .unwrap_or_default(),
            Self::Telegram { chat_id, .. } => format!("Chat {chat_id}"),
        }
    }

    /// Everything in it that opens something, for taking it out of what a server answered.
    pub fn secrets(&self) -> Vec<&str> {
        match self {
            Self::Ntfy { topic, token, .. } => token.iter().map(String::as_str).chain([topic.as_str()]).collect(),
            Self::Telegram { bot_token, .. } => vec![bot_token],
            Self::Discord { url } => vec![url, after_host(url)],
            Self::Webhook { url, token } => token
                .iter()
                .map(String::as_str)
                .chain([url.as_str(), after_host(url)])
                .collect(),
        }
    }
}

fn after_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);

    rest.split_once('/').map_or("", |(_, path)| path)
}

impl std::fmt::Debug for ChannelSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ChannelSettings({}, [secret])", self.address())
    }
}
