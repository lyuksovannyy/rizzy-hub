use hub_ops::proxy::{self, Header, Login, RedirectTo};
use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::model::{FillValue, create, update};
use laravel::prelude::*;
use laravel::task;
use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::models::{ClientSecret, Middleware, Proxy, Server, Service, ServiceDomain};
use crate::support::middlewares::{self, BUILT_IN, Pick};
use crate::support::proxies;

/// A proxy checks a password on every request, so a costlier hash would slow each picture of a page.
/// The hashes are encrypted here and readable by one user on the proxy's machine.
const BCRYPT_COST: u32 = 8;

const SHORTEST_PASSWORD: usize = 8;

#[laravel::input]
pub struct LoginInput {
    #[validate(max_length(60))]
    pub name: Option<String>,
    /// The name the user had when the form was opened. A new one had none.
    #[validate(max_length(60))]
    pub was: Option<String>,
    /// Empty keeps the one this user has.
    #[validate(max_length(72))]
    pub password: Option<String>,
}

#[laravel::input]
pub struct HeaderInput {
    #[validate(max_length(100))]
    pub name: Option<String>,
    /// As in `LoginInput`.
    #[validate(max_length(100))]
    pub was: Option<String>,
    /// Empty takes the header away. For a header of the request that has a value it means that it
    /// stays, because the page never saw it, and `removed` takes that one away.
    #[validate(max_length(2000))]
    pub value: Option<String>,
    #[serde(default)]
    pub removed: bool,
}

/// The options of every kind; `kind` says which are read.
#[laravel::input]
#[validate(authenticated)]
pub struct MiddlewareForm {
    #[validate(required, max_length(60))]
    pub name: String,
    #[validate(
        required,
        one_of(
            "ip_allow",
            "basic_auth",
            "rate_limit",
            "redirect",
            "strip_prefix",
            "request_headers",
            "response_headers"
        )
    )]
    pub kind: String,
    #[validate(max_items(50), each(max_length(64)))]
    pub sources: Option<Vec<String>>,
    #[validate(max_items(20))]
    pub users: Option<Vec<LoginInput>>,
    #[validate(min_value(1), max_value(1_000_000))]
    pub average: Option<u32>,
    #[validate(min_value(1), max_value(1_000_000))]
    pub burst: Option<u32>,
    #[validate(min_value(1), max_value(86_400))]
    pub period: Option<u32>,
    #[validate(one_of("host", "path"))]
    pub to: Option<String>,
    #[validate(max_length(253))]
    pub target: Option<String>,
    #[serde(default)]
    pub permanent: bool,
    #[validate(max_items(10), each(max_length(200)))]
    pub paths: Option<Vec<String>>,
    #[validate(max_items(20))]
    pub headers: Option<Vec<HeaderInput>>,
}

/// What can stand in front of a name: the built-in ones and those a person made, with the names that
/// have each.
pub async fn index() -> laravel::Result<Page> {
    let used = middlewares::by_domain().await?;
    let domains = ServiceDomain::query()
        .order_by(ServiceDomain::hostname.asc())
        .get()
        .await?;
    let services = Service::query().get().await?;
    let hosts = |value: &str| -> Vec<Value> {
        domains
            .iter()
            .filter(|domain| {
                used.get(&domain.id)
                    .is_some_and(|picks| picks.iter().any(|pick| pick.value == value))
            })
            .map(|domain| {
                let service = services.iter().find(|service| Some(service.id) == domain.service_id);
                json!({
                    "uuid": domain.uuid,
                    "hostname": domain.hostname,
                    "service": service.map(|service| json!({ "uuid": service.uuid, "name": service.name })),
                })
            })
            .collect()
    };

    let mut rows = Vec::new();
    for built_in in &BUILT_IN {
        let value = Pick::from(built_in).value;
        rows.push(json!({
            "uuid": null,
            "value": value,
            "name": built_in.name,
            "kind": built_in.key,
            "readable": true,
            "summary": built_in.summary,
            "options": null,
            "hosts": hosts(&value),
            "created_at": null,
        }));
    }
    for own in Middleware::query().order_by(Middleware::name.asc()).get().await? {
        let rule = own.rule();
        let value = own.uuid.to_string();
        rows.push(json!({
            "uuid": own.uuid,
            "value": value,
            "name": own.name,
            "kind": own.kind,
            "readable": rule.as_ref().is_some_and(|rule| rule.check().is_ok()),
            "summary": rule.as_ref().map(middlewares::summary),
            "options": rule.as_ref().map(middlewares::options),
            "hosts": hosts(&value),
            "created_at": own.created_at,
        }));
    }

    Ok(inertia::render("Middlewares/Index", props! { middlewares => rows }))
}

pub async fn store(Valid(form): Valid<MiddlewareForm>) -> laravel::Result<Redirect> {
    let name = free_name(&form, None).await?;
    let rule = rule(form, None).await?;

    create!(Middleware {
        name: &name,
        kind: rule.kind(),
        options: serde_json::to_string(&rule)?.as_str(),
    })
    .await?;
    inertia::flash("toast", format!("{name} added. Tick it on the names it is for."))?;

    Ok(Redirect::back())
}

/// Every proxy that serves a name with it is told before this answers, so the page can say who
/// goes on with the old one.
pub async fn update(
    hub: Section<Hub>,
    mut middleware: Middleware,
    Valid(form): Valid<MiddlewareForm>,
) -> laravel::Result<Redirect> {
    if form.kind != middleware.kind {
        invalid!(kind => "A middleware keeps its kind. Add another one instead.");
    }
    let name = free_name(&form, Some(&middleware)).await?;
    let stored = middleware.rule();
    let rule = rule(form, stored.as_ref()).await?;
    let domains = middlewares::used_by(&middleware).await?;
    if let Some(hostname) = middlewares::circle(&middleware, &rule, &domains).await? {
        invalid!(target => format!("{hostname} has this middleware, so its visitors would go round in a circle."));
    }

    if stored.as_ref() != Some(&rule) {
        let options = FillValue::<ClientSecret>::fill(serde_json::to_string(&rule)?.as_str()).await?;
        update!(middleware { name: &name, options }).await?;
    } else {
        update!(middleware { name: &name }).await?;
    }
    let missed = push(&hub, &domains).await?;
    if missed.is_empty() {
        inertia::flash("toast", format!("{name} saved."))?;
    } else {
        inertia::flash(
            "error",
            format!("{name} saved, but not everywhere.\n{}", missed.join("\n")),
        )?;
    }

    Ok(Redirect::back())
}

pub async fn destroy(middleware: Middleware) -> laravel::Result<Redirect> {
    let used = middlewares::used_by(&middleware).await?;
    if !used.is_empty() {
        let names: Vec<&str> = used.iter().map(|domain| domain.hostname.as_str()).collect();
        let names = match names[..] {
            [first, second, third, _, ..] => format!("{first}, {second}, {third} and {} more", names.len() - 3),
            _ => names.join(", "),
        };
        inertia::flash(
            "error",
            format!(
                "{} stands in front of {names}. Take it off there first.",
                middleware.name
            ),
        )?;
        return Ok(Redirect::back());
    }
    let name = middleware.name.clone();
    middleware.delete().await?;
    inertia::flash("toast", format!("{name} removed."))?;

    Ok(Redirect::back())
}

/// Tells the proxies that serve `domains` and aren't known to have what stands in front of them, also
/// when that is from an earlier change. One line for each that didn't take it.
async fn push(hub: &Hub, domains: &[ServiceDomain]) -> laravel::Result<Vec<String>> {
    let mut ids: Vec<u64> = domains.iter().map(|domain| domain.proxy_id).collect();
    ids.sort_unstable();
    ids.dedup();

    let mut missed = Vec::new();
    for id in ids {
        let Some(mut proxy) = Proxy::find(id).await? else {
            continue;
        };
        let mut waits = false;
        for domain in domains.iter().filter(|domain| domain.proxy_id == id) {
            waits |= !middlewares::are_taken(&proxy, domain, &middlewares::of(domain.id).await?);
        }
        if !waits {
            continue;
        }
        if let Err(error) = proxies::sync(hub, &mut proxy).await? {
            let server = Server::find_or_fail(proxy.server_id).await?;
            missed.push(format!(
                "The proxy on {} didn't confirm it and may go on as before. The hub tries again every minute: {error}",
                server.name
            ));
        }
    }

    Ok(missed)
}

async fn free_name(form: &MiddlewareForm, own: Option<&Middleware>) -> laravel::Result<String> {
    let wanted = form.name.to_lowercase();
    let built_in = BUILT_IN.iter().any(|built_in| built_in.name.to_lowercase() == wanted);
    let taken = Middleware::query()
        .get()
        .await?
        .iter()
        .any(|other| Some(other.id) != own.map(|own| own.id) && other.name.to_lowercase() == wanted);
    if built_in || taken {
        invalid!(name => "Another middleware has that name.");
    }

    Ok(form.name.clone())
}

/// What the form describes. `stored` has the passwords and header values that weren't typed again.
async fn rule(form: MiddlewareForm, stored: Option<&proxy::Middleware>) -> laravel::Result<proxy::Middleware> {
    let lines = |lines: Option<Vec<String>>| -> Vec<String> {
        let mut kept: Vec<String> = Vec::new();
        for line in lines.unwrap_or_default() {
            if !line.is_empty() && !kept.contains(&line) {
                kept.push(line);
            }
        }
        kept
    };
    let rule = match form.kind.as_str() {
        "ip_allow" => proxy::Middleware::IpAllow {
            sources: lines(form.sources),
        },
        "basic_auth" => proxy::Middleware::BasicAuth {
            users: logins(form.users.unwrap_or_default(), stored).await?,
        },
        "rate_limit" => proxy::Middleware::RateLimit {
            average: form.average.unwrap_or_default(),
            burst: form.burst.unwrap_or_default(),
            period: form.period.unwrap_or_default(),
        },
        "redirect" => {
            let to = match form.to.as_deref() {
                Some("path") => RedirectTo::Path,
                _ => RedirectTo::Host,
            };
            let target = form.target.unwrap_or_default();
            proxy::Middleware::Redirect {
                to,
                target: match to {
                    RedirectTo::Host => target.trim_end_matches('.').to_ascii_lowercase(),
                    RedirectTo::Path => target,
                },
                permanent: form.permanent,
            }
        }
        "strip_prefix" => proxy::Middleware::StripPrefix {
            paths: lines(form.paths),
        },
        kind => {
            let typed = form.headers.unwrap_or_default();
            let known = match stored {
                Some(proxy::Middleware::RequestHeaders { headers }) => headers.as_slice(),
                _ => &[],
            };
            let renamed: Vec<String> = typed.iter().filter_map(|header| header.was.clone()).collect();
            let headers = typed
                .into_iter()
                .map(|header| {
                    let name = header.name.unwrap_or_default();
                    let before = former(&name, header.was.as_deref(), &renamed);
                    let kept = known.iter().find(|known| Some(known.name.as_str()) == before);
                    let value = match header.value {
                        Some(value) => value,
                        None if header.removed => String::new(),
                        None => kept.map(|kept| kept.value.clone()).unwrap_or_default(),
                    };
                    Header { name, value }
                })
                .collect();
            match kind {
                "request_headers" => proxy::Middleware::RequestHeaders { headers },
                _ => proxy::Middleware::ResponseHeaders { headers },
            }
        }
    };
    if let Err(flaw) = rule.check() {
        invalid!(flaw.field.clone() => flaw.reason);
    }

    Ok(rule)
}

/// Under which name a row of a form was stored: the one it says it had, else its own, unless another
/// row had that.
fn former<'a>(name: &'a str, was: Option<&'a str>, renamed: &[String]) -> Option<&'a str> {
    was.or_else(|| Some(name).filter(|name| !renamed.iter().any(|other| other == name)))
}

async fn logins(typed: Vec<LoginInput>, stored: Option<&proxy::Middleware>) -> laravel::Result<Vec<Login>> {
    let known = match stored {
        Some(proxy::Middleware::BasicAuth { users }) => users.as_slice(),
        _ => &[],
    };
    let renamed: Vec<String> = typed.iter().filter_map(|user| user.was.clone()).collect();
    let mut logins = Vec::new();
    for (at, user) in typed.into_iter().enumerate() {
        let name = user.name.unwrap_or_default();
        let before = former(&name, user.was.as_deref(), &renamed);
        let kept = known.iter().find(|known| Some(known.name.as_str()) == before);
        let hash = match (user.password, kept) {
            (Some(password), _) => {
                if password.chars().count() < SHORTEST_PASSWORD {
                    invalid!(format!("users.{at}.password") => format!("Use at least {SHORTEST_PASSWORD} characters."));
                }
                match task::spawn_blocking(move || bcrypt::non_truncating_hash(password, BCRYPT_COST)).await? {
                    Ok(hash) => hash,
                    Err(_) => invalid!(format!("users.{at}.password") => "Use a shorter password: 72 bytes at most."),
                }
            }
            (None, Some(kept)) => kept.hash.clone(),
            (None, None) => invalid!(format!("users.{at}.password") => "Type a password."),
        };
        logins.push(Login { name, hash });
    }

    Ok(logins)
}
