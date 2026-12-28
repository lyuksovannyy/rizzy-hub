use laravel::config::Section;
use laravel::foundation::ApplicationBuilder;
use laravel::http::MiddlewareConfig;
use laravel::http::middleware::TrimStrings;
use laravel::time::ToSpan;
use laravel::{Application, inertia, model};

use crate::config::hub::Hub;
use crate::http::middleware::{HandleInertiaRequests, forget_expired_unlock};
use crate::models::User;
use crate::routes;
use crate::support::{deploys, guards, rollout_recovery};

laravel::db::migrations!(fn migrations = "database/migrations");

/// What a refused form must never leave in the sessions table as old input. The pages keep what
/// was typed themselves and don't read it back. Names of new fields that take a secret go here.
pub const SECRET_FIELDS: &[&str] = &[
    "access_key",
    "api_key",
    "block",
    "client_secret",
    "code",
    "compose",
    "content",
    "credential",
    "env",
    // A pasted address may have a login in it.
    "git_url",
    "headers",
    "recovery_key",
    "repository",
    "secret",
    "secret_key",
    "token",
    "users",
    "webhook_secret",
    "webhook_url",
];

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .channels(routes::channels::routes)
                .health("/up");
        })
        .with_errors(|errors, _| {
            errors.dont_flash(SECRET_FIELDS.iter().copied());
        })
        .with_middleware(|middleware, config| {
            trust_proxies(middleware, config.section::<Hub>());
            // Files are saved to the byte: a line break less at the end would be an edit. And "a " is
            // another file than "a"...
            let exact = [
                "block",
                "compose",
                "content",
                "content.compose",
                "content.env",
                "file_name",
                "path",
            ]
            .map(String::from);
            // The passwords of a middleware, as many as its form takes.
            let passwords = (0..20).map(|user| format!("users.{user}.password"));
            middleware.replace(TrimStrings::except(exact.into_iter().chain(passwords)));
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests))
                    .append(forget_expired_unlock);
            });
        })
        .with_ticks(|ticks, _| {
            ticks
                .every(1.minutes(), async |hub: Section<Hub>| guards::reopen(&hub).await)
                .name("reopen-guards")
                .when(|host| host.is_server());
            ticks
                .every(1.minutes(), async |hub: Section<Hub>| {
                    deploys::resume_waiting(&hub).await
                })
                .name("waiting-deploys")
                .when(|host| host.is_server());
            ticks
                .every(1.minutes(), async |hub: Section<Hub>| {
                    rollout_recovery::settle_cut_off(&hub).await
                })
                .name("cut-off-rollouts")
                .when(|host| host.is_server());
        })
}

/// A mistake in the setting trusts nobody: the hub then takes its proxy for the visitor, but
/// nobody can pass for someone else.
fn trust_proxies(middleware: &mut MiddlewareConfig, hub: &Hub) {
    let trusted = hub
        .trusted_proxies()
        .map_err(|everyone| format!("`{everyone}` would trust everyone"))
        .and_then(|proxies| {
            middleware
                .try_trust_proxies(proxies)
                .map(drop)
                .map_err(|e| e.to_string())
        });
    if let Err(error) = trusted {
        tracing::error!("HUB_TRUSTED_PROXIES is ignored: {error}");
    }
}

pub fn create() -> Application {
    configure().create()
}
