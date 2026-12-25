use laravel::config::Section;
use laravel::foundation::ApplicationBuilder;
use laravel::time::ToSpan;
use laravel::{Application, inertia, model};

use crate::config::hub::Hub;
use crate::http::middleware::{HandleInertiaRequests, forget_expired_unlock};
use crate::models::User;
use crate::routes;
use crate::support::guards;

laravel::db::migrations!(fn migrations = "database/migrations");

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
        .with_middleware(|middleware, _| {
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
        })
}

pub fn create() -> Application {
    configure().create()
}
