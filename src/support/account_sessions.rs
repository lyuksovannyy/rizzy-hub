//! Where an account is signed in, read from the framework's `sessions` table, and ending that
//! from another device. A session's ID opens the hub, so pages only ever see its hash.

use laravel::auth::Auth;
use laravel::config::session::Driver;
use laravel::db::{self, col};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::models::User;
use crate::support::{unlock, user_agents};

/// The framework's "remember me" cookie: 400 days, made by password logins.
const REMEMBER: &str = "remember_web";

#[derive(Serialize)]
pub struct OpenSession {
    pub id: String,
    pub device: String,
    pub ip: Option<String>,
    pub last_seen: Timestamp,
    pub current: bool,
}

/// Every session of the account that still opens the hub, the latest used first. Nothing when
/// sessions aren't kept in the database.
pub async fn open(user: &User, current: &Session) -> laravel::Result<Option<Vec<OpenSession>>> {
    let config = &laravel::config().session;
    if !matches!(config.driver, Driver::Database) {
        return Ok(None);
    }
    let alive_since = laravel::now()
        .timestamp()
        .checked_sub(*config.lifetime)
        .unwrap_or(Timestamp::MIN);
    let rows: Vec<(String, Option<String>, Option<String>, Timestamp)> = db::table(config.table.as_str())
        .select(["id", "ip_address", "user_agent", "last_activity"])
        .filter(col("user_id").eq(user.id))
        .filter(col("last_activity").ge(alive_since))
        .order_by(col("last_activity").desc())
        .get()
        .await?;
    let current = current.id();

    Ok(Some(
        rows.into_iter()
            .map(|(id, ip, agent, last_seen)| OpenSession {
                id: public_id(&id),
                device: user_agents::describe(agent.as_deref().unwrap_or_default()),
                ip,
                last_seen,
                current: id == current,
            })
            .collect(),
    ))
}

/// Ends the account's sessions that `wanted` picks by their public ID, and closes the terminals
/// they hold open.
pub async fn end(user: &User, wanted: impl Fn(&str) -> bool) -> laravel::Result<()> {
    let config = &laravel::config().session;
    if !matches!(config.driver, Driver::Database) {
        return Ok(());
    }
    let rows: Vec<(String, String)> = db::table(config.table.as_str())
        .select(["id", "payload"])
        .filter(col("user_id").eq(user.id))
        .get()
        .await?;

    for (id, payload) in rows {
        if !wanted(&public_id(&id)) {
            continue;
        }
        db::table(config.table.as_str())
            .filter(col("id").eq(&id))
            .delete()
            .await?;
        let payload = if config.encrypt {
            laravel::crypt::decrypt_string(&payload).unwrap_or_default()
        } else {
            payload
        };
        unlock::end_stored(&payload);
    }

    Ok(())
}

/// Makes every "remember me" cookie of the account useless, or an ended session would open itself
/// again. This browser gets a new one if it had one that worked.
pub async fn forget_browsers(auth: &Auth<User>, request: &Request, user: &mut User) -> laravel::Result<()> {
    let remembered = request
        .cookie(REMEMBER)
        .and_then(|cookie| serde_json::from_str::<serde_json::Value>(&cookie).ok())
        .is_some_and(|cookie| {
            user.remember_token
                .as_ref()
                .is_some_and(|token| cookie["token"] == token.as_str())
        });
    update!(user {
        remember_token: laravel::auth::RememberToken::from(laravel::str::random(60)),
    })
    .await?;
    if remembered {
        auth.login(user).remember(true).await?;
    }

    Ok(())
}

pub fn public_id(id: &str) -> String {
    hex::encode(&Sha256::digest(id)[..16])
}
