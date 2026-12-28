use hub_ops::proxy;
use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::ClientSecret;

/// What a proxy does with the requests of the names that were given it: who may come, how often,
/// and what is changed on the way. A person made it and may give it to many names.
#[model(route_key = "uuid", hooks)]
pub struct Middleware {
    #[serde(skip)]
    pub id: u64,
    pub uuid: Uuid,
    pub name: String,
    /// As in the options, and still there when those can't be read: a lost rule about who gets in
    /// must close its names.
    pub kind: String,
    /// `hub_ops::proxy::Middleware` as JSON. It may hold password hashes and keys.
    #[serde(skip)]
    pub options: ClientSecret,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Middleware {
    /// `None` when no key the hub has opens the options any more, or they say nothing of its kind.
    pub fn rule(&self) -> Option<proxy::Middleware> {
        let rule: proxy::Middleware = serde_json::from_str(&self.options.reveal()?).ok()?;

        (rule.kind() == self.kind).then_some(rule)
    }
}

crate::models::public_id!(Middleware);
