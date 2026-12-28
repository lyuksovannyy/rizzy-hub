//! The middlewares in front of names: the built-in ones, those a person made, and what a proxy is
//! told about them. A rule about who gets in that can't be built closes its names; any other is
//! left out. Authentik's sign-in is none of these: `support::guards` has that.

use std::collections::{BTreeMap, HashMap};

use hub_ops::proxy::{self, Protocol, RedirectTo, Scope};
use laravel::model::create;
use laravel::validation::invalid;
use ring::hmac;
use serde_json::{Value, json};

use crate::models::{DomainMiddleware, Middleware, Proxy, ServiceDomain};
use crate::support::proxies::scope_for;

/// One without options, which every hub has.
pub struct BuiltIn {
    pub key: &'static str,
    pub name: &'static str,
    /// What it does, for a list.
    pub summary: &'static str,
    rule: proxy::Middleware,
}

pub const BUILT_IN: [BuiltIn; 2] = [
    BuiltIn {
        key: "security-headers",
        name: "Security headers",
        summary: "Tells browsers not to guess file types, not to show the site inside others and to keep its addresses to themselves",
        rule: proxy::Middleware::SecurityHeaders,
    },
    BuiltIn {
        key: "compress",
        name: "Compression",
        summary: "Sends text smaller to browsers that can unpack it",
        rule: proxy::Middleware::Compress,
    },
];

/// How a form names a built-in one; the others go by their UUID.
const BUILT_IN_PREFIX: &str = "builtin:";

/// A middleware that a name has or is to get.
#[derive(Clone)]
pub struct Pick {
    id: Option<u64>,
    /// What forms and pages call it.
    pub value: String,
    pub name: String,
    pub kind: String,
    /// `None` when its options can't be read any more.
    rule: Option<proxy::Middleware>,
}

impl PartialEq for Pick {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl From<&Middleware> for Pick {
    fn from(own: &Middleware) -> Self {
        Self {
            id: Some(own.id),
            value: own.uuid.to_string(),
            name: own.name.clone(),
            kind: own.kind.clone(),
            rule: own.rule(),
        }
    }
}

impl From<&BuiltIn> for Pick {
    fn from(built_in: &BuiltIn) -> Self {
        Self {
            id: None,
            value: format!("{BUILT_IN_PREFIX}{}", built_in.key),
            name: built_in.name.to_owned(),
            kind: built_in.key.to_owned(),
            rule: Some(built_in.rule.clone()),
        }
    }
}

impl Pick {
    /// Whether it decides who gets in.
    pub fn is_access(&self) -> bool {
        proxy::is_access(&self.kind)
    }

    pub fn asks_password(&self) -> bool {
        self.kind == "basic_auth"
    }

    fn built_in_key(&self) -> Option<&str> {
        self.value.strip_prefix(BUILT_IN_PREFIX)
    }

    /// The options as they may go to a proxy.
    fn usable(&self) -> Result<&proxy::Middleware, String> {
        let Some(rule) = &self.rule else {
            return Err("its options can't be read, because APP_KEY has changed".into());
        };

        rule.check().map(|()| rule).map_err(|flaw| flaw.reason)
    }

    fn row(&self) -> Value {
        json!({ "value": self.value, "name": self.name, "kind": self.kind, "readable": self.usable().is_ok() })
    }
}

/// The middlewares a form names. `values` are UUIDs, or `builtin:` and a key.
pub async fn picked(values: &[String]) -> laravel::Result<Vec<Pick>> {
    let mut picks: Vec<Pick> = Vec::new();
    for value in values {
        let pick = match value.strip_prefix(BUILT_IN_PREFIX) {
            Some(key) => BUILT_IN.iter().find(|built_in| built_in.key == key).map(Pick::from),
            None => Middleware::by_uuid(value).await?.as_ref().map(Pick::from),
        };
        match pick {
            Some(pick) if picks.contains(&pick) => {}
            Some(pick) => picks.push(pick),
            None => {
                invalid!(middlewares => "One of them was removed meanwhile. Open this again and pick from the list.")
            }
        }
    }

    Ok(picks)
}

/// The name middlewares are chosen for, as it will be.
pub struct Setting<'a> {
    pub hostname: &'a str,
    pub protocol: Protocol,
    /// Whether the hub gave this name itself.
    pub managed: bool,
    /// Whether Authentik asks its visitors to sign in.
    pub signs_in: bool,
    /// Whether it goes through Cloudflare.
    pub proxied: bool,
}

/// Refuses what doesn't go together.
pub async fn check(picks: &[Pick], setting: &Setting<'_>) -> laravel::Result<()> {
    if picks.is_empty() {
        return Ok(());
    }
    if setting.protocol != Protocol::Http {
        invalid!(middlewares => "Only HTTPS names can have middlewares.");
    }
    if setting.managed {
        invalid!(middlewares => "The name the hub gave a service can only have the Authentik sign-in: the hub's own parts use it.");
    }
    let passwords = picks.iter().filter(|pick| pick.asks_password()).count();
    if passwords > 0 && setting.signs_in {
        invalid!(middlewares => "Pick a password or the Authentik sign-in, not both.");
    }
    if passwords > 1 {
        invalid!(middlewares => "Pick one password middleware. It can hold several users.");
    }
    if setting.proxied
        && scope_for(setting.hostname) == Scope::Public
        && let Some(pick) = picks.iter().find(|pick| needs_visitors(&pick.kind))
    {
        invalid!(middlewares => format!("{BEHIND_CLOUDFLARE} Turn the cloud off, or leave {} out.", pick.name));
    }
    let hostname = setting.hostname;
    let mut hops = None;
    for pick in picks {
        let Some(target) = pick.rule.as_ref().and_then(other_host) else {
            continue;
        };
        if target == hostname {
            invalid!(middlewares => format!("{} sends visitors to {hostname} itself, round in a circle.", pick.name));
        }
        if hops.is_none() {
            hops = Some(Hops::all().await?);
        }
        if hops.as_ref().is_some_and(|hops| hops.lead_from(target, hostname)) {
            invalid!(middlewares => format!("{} sends visitors to {target}, and that sends them back to {hostname}, round in a circle.", pick.name));
        }
    }

    Ok(())
}

pub const BEHIND_CLOUDFLARE: &str = "Behind Cloudflare the proxy sees only Cloudflare's addresses.";

/// Whether it goes by the visitor's address.
pub fn needs_visitors(kind: &str) -> bool {
    ["ip_allow", "rate_limit"].contains(&kind)
}

/// The host a redirect sends every visitor to.
fn other_host(rule: &proxy::Middleware) -> Option<&str> {
    match rule {
        proxy::Middleware::Redirect {
            to: RedirectTo::Host,
            target,
            ..
        } => Some(target),
        _ => None,
    }
}

/// Which names send their visitors to which others.
#[derive(Default)]
struct Hops(HashMap<String, Vec<String>>);

impl Hops {
    async fn all() -> laravel::Result<Self> {
        Self::without(None).await
    }

    /// Those of every middleware but `left_out`.
    async fn without(left_out: Option<u64>) -> laravel::Result<Self> {
        let picks = by_domain().await?;
        let ids: Vec<u64> = picks.keys().copied().collect();
        let mut hops = Self::default();
        for domain in ServiceDomain::query()
            .filter(ServiceDomain::id.is_in(ids))
            .get()
            .await?
        {
            let picks = picks.get(&domain.id).into_iter().flatten();
            for pick in picks.filter(|pick| left_out.is_none() || pick.id != left_out) {
                if let Some(target) = pick.rule.as_ref().and_then(other_host) {
                    hops.add(&domain.hostname, target);
                }
            }
        }

        Ok(hops)
    }

    fn add(&mut self, from: &str, to: &str) {
        self.0.entry(from.to_owned()).or_default().push(to.to_owned());
    }

    /// Whether a visitor of `from` ends up at `to`, however many names are between them.
    fn lead_from(&self, from: &str, to: &str) -> bool {
        let mut seen = vec![from];
        let mut next = 0;
        while let Some(name) = seen.get(next).copied() {
            next += 1;
            for target in self.0.get(name).into_iter().flatten() {
                if target == to {
                    return true;
                }
                if !seen.contains(&target.as_str()) {
                    seen.push(target);
                }
            }
        }

        false
    }
}

/// A name in `domains` whose visitors would come back to it if `middleware`, which they all have,
/// became `rule`.
pub async fn circle(
    middleware: &Middleware,
    rule: &proxy::Middleware,
    domains: &[ServiceDomain],
) -> laravel::Result<Option<String>> {
    let Some(target) = other_host(rule) else {
        return Ok(None);
    };
    let mut hops = Hops::without(Some(middleware.id)).await?;
    for domain in domains {
        hops.add(&domain.hostname, target);
    }

    Ok(domains
        .iter()
        .map(|domain| &domain.hostname)
        .find(|hostname| hops.lead_from(hostname, hostname))
        .cloned())
}

/// What stands in front of every name, by the domain's id.
pub async fn by_domain() -> laravel::Result<HashMap<u64, Vec<Pick>>> {
    let own = Middleware::query().get().await?;
    let mut found: HashMap<u64, Vec<Pick>> = HashMap::new();
    for row in DomainMiddleware::query()
        .order_by(DomainMiddleware::id.asc())
        .get()
        .await?
    {
        let pick = pick_of(&row, |id| own.iter().find(|own| own.id == id).map(Pick::from));
        found.entry(row.service_domain_id).or_default().push(pick);
    }

    Ok(found)
}

/// What stands in front of one name.
pub async fn of(domain_id: u64) -> laravel::Result<Vec<Pick>> {
    let rows = DomainMiddleware::query()
        .filter(DomainMiddleware::service_domain_id.eq(domain_id))
        .order_by(DomainMiddleware::id.asc())
        .get()
        .await?;
    let ids: Vec<u64> = rows.iter().filter_map(|row| row.middleware_id).collect();
    let own = Middleware::query().filter(Middleware::id.is_in(ids)).get().await?;

    Ok(rows
        .iter()
        .map(|row| pick_of(row, |id| own.iter().find(|own| own.id == id).map(Pick::from)))
        .collect())
}

/// One the hub doesn't know, such as a built-in one of a newer version, may have been about who gets
/// in, so it counts as that.
fn pick_of(row: &DomainMiddleware, own: impl Fn(u64) -> Option<Pick>) -> Pick {
    let known = match (row.middleware_id, row.builtin.as_deref()) {
        (Some(id), _) => own(id),
        (None, Some(key)) => BUILT_IN.iter().find(|built_in| built_in.key == key).map(Pick::from),
        (None, None) => None,
    };

    known.unwrap_or_else(|| Pick {
        id: row.middleware_id,
        value: format!("{BUILT_IN_PREFIX}{}", row.builtin.as_deref().unwrap_or_default()),
        name: "An unknown middleware".into(),
        kind: "ip_allow".into(),
        rule: None,
    })
}

/// Makes `picks` what stands in front of a name. Call it in the transaction that writes the name.
pub async fn write(domain_id: u64, picks: &[Pick]) -> laravel::Result<()> {
    let before = of(domain_id).await?;
    for pick in before.iter().filter(|pick| !picks.contains(pick)) {
        remove(domain_id, pick).await?;
    }
    for pick in picks.iter().filter(|pick| !before.contains(pick)) {
        create!(DomainMiddleware {
            service_domain_id: domain_id,
            middleware_id: pick.id,
            builtin: pick.built_in_key().map(str::to_owned),
        })
        .await?;
    }

    Ok(())
}

pub async fn remove(domain_id: u64, pick: &Pick) -> laravel::Result<()> {
    let row = DomainMiddleware::query().filter(DomainMiddleware::service_domain_id.eq(domain_id));
    let row = match pick.id {
        Some(id) => row.filter(DomainMiddleware::middleware_id.eq(id)),
        None => row.filter(DomainMiddleware::builtin.eq(pick.built_in_key().unwrap_or_default())),
    };

    row.delete().await.map(drop)
}

/// What a proxy is told to do with the requests of one name.
#[derive(Default)]
pub struct ForRoute {
    pub middlewares: Vec<(String, proxy::Middleware)>,
    /// A rule about who gets in can't be built.
    pub closed: bool,
    /// One line for each that couldn't.
    pub notes: String,
}

impl ForRoute {
    /// Stands for all of it, so the hub can tell whether a proxy has it. `None` when there is nothing.
    /// Keyed: it covers password hashes and the values of headers.
    pub fn fingerprint(&self) -> Option<String> {
        if self.middlewares.is_empty() && !self.closed {
            return None;
        }
        let rules: BTreeMap<&str, Value> = self
            .middlewares
            .iter()
            .map(|(key, rule)| (key.as_str(), json!(rule)))
            .collect();
        let app_key = laravel::config().app.key.clone().unwrap_or_default();
        let key = hmac::Key::new(hmac::HMAC_SHA256, app_key.as_bytes());

        Some(hex::encode(hmac::sign(
            &key,
            json!([rules, self.closed]).to_string().as_bytes(),
        )))
    }
}

/// Whether the proxy is known to do what `picks` say for the domain. What counts is what it took, not
/// what it should do.
pub fn are_taken(proxy: &Proxy, domain: &ServiceDomain, picks: &[Pick]) -> bool {
    let wanted = for_route(&domain.hostname, picks).fingerprint();

    match &proxy.guards {
        Some(told) => told.has_rules(domain.uuid, wanted.as_deref()),
        None => wanted.is_none(),
    }
}

pub fn for_route(hostname: &str, picks: &[Pick]) -> ForRoute {
    let mut route = ForRoute::default();
    for pick in picks {
        match pick.usable() {
            Ok(rule) => {
                let key = pick.id.map_or_else(|| pick.kind.clone(), |id| id.to_string());
                route.middlewares.push((key, rule.clone()));
            }
            Err(reason) => {
                route.closed |= pick.is_access();
                let left = if pick.is_access() {
                    "answers 503: its rule about who gets in"
                } else {
                    "goes without its middleware"
                };
                route.notes.push_str(&format!(
                    "! {hostname} {left}, {}, can't be used: {reason}. Open it under Middlewares and save it again\n",
                    pick.name
                ));
            }
        }
    }

    route
}

/// The names that have a middleware somebody made.
pub async fn used_by(middleware: &Middleware) -> laravel::Result<Vec<ServiceDomain>> {
    let ids: Vec<u64> = DomainMiddleware::query()
        .filter(DomainMiddleware::middleware_id.eq(middleware.id))
        .get()
        .await?
        .into_iter()
        .map(|row| row.service_domain_id)
        .collect();

    ServiceDomain::query()
        .filter(ServiceDomain::id.is_in(ids))
        .order_by(ServiceDomain::hostname.asc())
        .get()
        .await
}

/// The middlewares of a name, for a page.
pub fn rows(picks: &[Pick]) -> Vec<Value> {
    picks.iter().map(Pick::row).collect()
}

/// The options as a form shows them: of a login only its name, and of a header for the app, which is
/// often a key, only whether it has a value.
pub fn options(rule: &proxy::Middleware) -> Value {
    match rule {
        proxy::Middleware::BasicAuth { users } => {
            let users: Vec<Value> = users.iter().map(|user| json!({ "name": user.name })).collect();
            json!({ "users": users })
        }
        proxy::Middleware::RequestHeaders { headers } => {
            let headers: Vec<Value> = headers
                .iter()
                .map(|header| json!({ "name": header.name, "has_value": !header.value.is_empty() }))
                .collect();
            json!({ "headers": headers })
        }
        _ => serde_json::to_value(rule).unwrap_or_default(),
    }
}

/// What its options come to, in one line.
pub fn summary(rule: &proxy::Middleware) -> String {
    use proxy::Middleware as Rule;

    let few = |of: Vec<&str>| match of[..] {
        [first, second, third, _, ..] => format!("{first}, {second}, {third} and {} more", of.len() - 3),
        _ => of.join(", "),
    };
    match rule {
        Rule::IpAllow { sources } => format!("Lets in {}", few(sources.iter().map(String::as_str).collect())),
        Rule::BasicAuth { users } => format!("Lets in {}", few(users.iter().map(|user| user.name.as_str()).collect())),
        Rule::RateLimit { average, burst, period } => {
            let per = if *period == 1 {
                "second".to_owned()
            } else {
                format!("{period} seconds")
            };
            format!("{average} per {per} from one address, {burst} at once")
        }
        Rule::Redirect {
            to: RedirectTo::Host,
            target,
            ..
        } => format!("Sends everything to {target}"),
        Rule::Redirect {
            to: RedirectTo::Path,
            target,
            ..
        } => format!("Opens at {target}"),
        Rule::StripPrefix { paths } => format!("Takes {} off", few(paths.iter().map(String::as_str).collect())),
        Rule::RequestHeaders { headers } | Rule::ResponseHeaders { headers } => {
            let names: BTreeMap<&str, ()> = headers.iter().map(|header| (header.name.as_str(), ())).collect();
            format!("Sets {}", few(names.into_keys().collect()))
        }
        Rule::SecurityHeaders | Rule::Compress => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_ones_go_by_their_own_kind() {
        for built_in in &BUILT_IN {
            assert_eq!(built_in.rule.kind(), built_in.key);
            assert!(!Pick::from(built_in).is_access());
        }
    }

    #[test]
    fn a_lost_rule_closes_a_name_only_when_it_says_who_gets_in() {
        let lost = |kind: &str| Pick {
            id: Some(7),
            value: String::new(),
            name: "Office".into(),
            kind: kind.into(),
            rule: None,
        };
        for (kind, closed) in [
            ("ip_allow", true),
            ("basic_auth", true),
            ("rate_limit", false),
            ("strip_prefix", false),
        ] {
            let route = for_route("web.example.com", &[lost(kind), Pick::from(&BUILT_IN[0])]);
            assert_eq!(route.closed, closed, "{kind}");
            assert_eq!(route.middlewares.len(), 1);
            assert!(route.notes.contains("Office"), "{}", route.notes);
        }
    }
}
