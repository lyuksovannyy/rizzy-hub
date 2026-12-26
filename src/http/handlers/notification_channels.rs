use laravel::db::Json as DbJson;
use laravel::inertia;
use laravel::model::{FillValue, create, update};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, invalid};

use serde_json::{Value, json};

use crate::models::{ChannelKind, ChannelSettings, ClientSecret, NotificationChannel};
use crate::support::notifications::Kind;

/// The tab of the Notifications page that lists them.
pub const PAGE: &str = "/notifications?tab=channels";

const DISCORD_HOSTS: [&str; 4] = ["discord.com", "discordapp.com", "ptb.discord.com", "canary.discord.com"];

/// Addresses and tokens are never sent to the page. On edit, whatever is left empty keeps its
/// value, unless the address changes: then what opened the old one is not sent to the new one.
#[laravel::input]
#[validate(authenticated)]
pub struct ChannelForm {
    #[validate(required, max_length(100))]
    pub name: String,
    pub kind: ChannelKind,
    pub events: Option<Vec<Kind>>,
    /// ntfy's server, or the webhook's address.
    #[validate(max_length(2000))]
    pub url: Option<String>,
    #[validate(max_length(64), regex("^[A-Za-z0-9_-]*$"))]
    pub topic: Option<String>,
    #[validate(max_length(1000))]
    pub token: Option<String>,
    #[validate(max_length(64), regex("^(-?[0-9]+|@[A-Za-z0-9_]+)?$"))]
    pub chat_id: Option<String>,
    #[validate(min_value(1))]
    pub thread_id: Option<i64>,
    /// Only read on edit: a new channel starts on.
    #[serde(default)]
    pub enabled: bool,
}

/// Where the list was before it became a tab.
pub async fn index() -> Redirect {
    Redirect::to(PAGE)
}

/// Every channel as the list shows it.
pub async fn rows() -> laravel::Result<Vec<Value>> {
    Ok(NotificationChannel::query()
        .order_by(NotificationChannel::name.asc())
        .order_by(NotificationChannel::id.asc())
        .get()
        .await?
        .into_iter()
        .map(|channel| {
            let settings = channel.target();
            // The parts that are no secret, so an edit starts from what is there.
            let (server, chat_id, thread_id) = match &settings {
                Some(ChannelSettings::Ntfy { server, .. }) => (Some(server.clone()), None, None),
                Some(ChannelSettings::Telegram { chat_id, thread_id, .. }) => (None, Some(chat_id.clone()), *thread_id),
                _ => (None, None, None),
            };
            json!({
                "channel": channel,
                "readable": settings.is_some(),
                "server": server,
                "chat_id": chat_id,
                "thread_id": thread_id,
            })
        })
        .collect())
}

pub async fn store(request: Request) -> laravel::Result<Redirect> {
    create(request).await.or_else(send_back)
}

pub async fn update(channel: NotificationChannel, request: Request) -> laravel::Result<Redirect> {
    change(channel, request).await.or_else(send_back)
}

/// What it was told stays in the list of notifications.
pub async fn destroy(channel: NotificationChannel) -> laravel::Result<Redirect> {
    let name = channel.name.clone();
    channel.delete().await?;
    inertia::flash("toast", format!("{name} removed."))?;

    Ok(Redirect::to(PAGE))
}

/// Returns a refused form without what was typed. The browser still has that, and the session
/// would keep the tokens in plain text.
fn send_back(error: laravel::Error) -> laravel::Result<Redirect> {
    match error.downcast_ref::<InvalidInput>() {
        Some(invalid) => Ok(Redirect::back().with_errors(invalid)),
        None => Err(error),
    }
}

async fn create(request: Request) -> laravel::Result<Redirect> {
    let form: ChannelForm = request.validate().await?;
    let events = events(&form)?;
    let settings = settings(&form, None)?;

    create!(NotificationChannel {
        name: form.name.trim(),
        kind: form.kind,
        settings: serde_json::to_string(&settings)?.as_str(),
        address: settings.address(),
        events: DbJson(events),
        enabled: true,
    })
    .await?;
    inertia::flash("toast", format!("{} added. Send it a test message.", form.name.trim()))?;

    Ok(Redirect::to(PAGE))
}

async fn change(mut channel: NotificationChannel, request: Request) -> laravel::Result<Redirect> {
    let form: ChannelForm = request.validate().await?;
    if form.kind != channel.kind {
        invalid!(kind => "A channel keeps its service. Add another one instead.");
    }
    let events = events(&form)?;
    let stored = channel.target();
    let settings = settings(&form, stored.as_ref())?;
    let changed = stored.as_ref() != Some(&settings);

    update!(channel {
        name: form.name.trim(),
        address: settings.address(),
        events: DbJson(events),
        enabled: form.enabled,
    })
    .await?;
    if changed {
        let settings = FillValue::<ClientSecret>::fill(serde_json::to_string(&settings)?.as_str()).await?;
        update!(channel {
            settings,
            last_error: None::<String>,
        })
        .await?;
    }
    inertia::flash("toast", format!("{} saved.", channel.name))?;

    Ok(Redirect::to(PAGE))
}

fn events(form: &ChannelForm) -> laravel::Result<Vec<Kind>> {
    let wanted = form.events.as_deref().unwrap_or_default();
    if wanted.is_empty() {
        invalid!(events => "Pick at least one thing to be told about.");
    }

    Ok(Kind::ALL.into_iter().filter(|kind| wanted.contains(kind)).collect())
}

fn settings(form: &ChannelForm, stored: Option<&ChannelSettings>) -> laravel::Result<ChannelSettings> {
    let typed = |field: &Option<String>| {
        field
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let (address, topic, token, chat_id) = (
        typed(&form.url),
        typed(&form.topic),
        typed(&form.token),
        typed(&form.chat_id),
    );

    Ok(match form.kind {
        ChannelKind::Ntfy => {
            let server = web_address(&address.unwrap_or_else(|| "https://ntfy.sh".into()))?
                .trim_end_matches('/')
                .to_owned();
            let (kept_topic, kept_token) = match stored {
                Some(ChannelSettings::Ntfy {
                    server: known,
                    topic,
                    token,
                }) if *known == server => (Some(topic.clone()), token.clone()),
                _ => (None, None),
            };
            let Some(topic) = topic.or(kept_topic) else {
                invalid!(topic => if stored.is_some() {
                    "The server changed, so type the topic again."
                } else {
                    "Type the topic you subscribed to."
                });
            };
            ChannelSettings::Ntfy {
                server,
                topic,
                token: token.or(kept_token),
            }
        }
        ChannelKind::Telegram => {
            let kept = match stored {
                Some(ChannelSettings::Telegram { bot_token, .. }) => Some(bot_token.clone()),
                _ => None,
            };
            let Some(bot_token) = token.or(kept) else {
                invalid!(token => "Paste the token @BotFather gave the bot.");
            };
            // It becomes part of an address, so nothing else may be in it.
            let shaped = bot_token.split_once(':').is_some_and(|(id, key)| {
                !id.is_empty()
                    && id.chars().all(|c| c.is_ascii_digit())
                    && !key.is_empty()
                    && key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            });
            if !shaped {
                invalid!(token => "A bot token looks like 123456:ABC-DEF1234.");
            }
            let Some(chat_id) = chat_id else {
                invalid!(chat_id => "Type the chat's ID, such as 123456789, or a channel's @name.");
            };
            ChannelSettings::Telegram {
                bot_token,
                chat_id,
                thread_id: form.thread_id,
            }
        }
        ChannelKind::Discord => {
            let kept = match stored {
                Some(ChannelSettings::Discord { url }) => Some(url.clone()),
                _ => None,
            };
            let Some(url) = address.or(kept) else {
                invalid!(url => "Paste the webhook URL from the channel's settings in Discord.");
            };
            let discord = url::Url::parse(&url).is_ok_and(|url| {
                url.scheme() == "https"
                    && url.host_str().is_some_and(|host| DISCORD_HOSTS.contains(&host))
                    && url.path().starts_with("/api/webhooks/")
            });
            if !discord {
                invalid!(url => "A Discord webhook URL starts with https://discord.com/api/webhooks/.");
            }
            ChannelSettings::Discord { url }
        }
        ChannelKind::Webhook => {
            let (kept_url, kept_token) = match stored {
                Some(ChannelSettings::Webhook { url, token }) => (Some(url.clone()), token.clone()),
                _ => (None, None),
            };
            match (address, kept_url) {
                (Some(url), kept_url) => {
                    let url = web_address(&url)?;
                    let same = kept_url.as_ref() == Some(&url);
                    ChannelSettings::Webhook {
                        token: token.or(kept_token.filter(|_| same)),
                        url,
                    }
                }
                (None, Some(url)) => ChannelSettings::Webhook {
                    url,
                    token: token.or(kept_token),
                },
                (None, None) => invalid!(url => "Type the address to send to."),
            }
        }
    })
}

/// A server at home is a normal place to send to, so plain http and private addresses are fine.
fn web_address(address: &str) -> laravel::Result<String> {
    let valid = url::Url::parse(address).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
    });
    if !valid {
        invalid!(url => "Type a full address, such as https://ntfy.example.com, without a login in it.");
    }

    Ok(address.to_owned())
}
