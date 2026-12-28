use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::config::hub::Hub;
use crate::models::{Maintenance, Service};
use crate::support::displays::Displays;
use crate::support::image_updates::{self, Standing};
use crate::support::machines::Machine;
use crate::support::{cleanups, deploys};

/// Each card of the page sends its own fields; what isn't sent stays as it is.
#[laravel::input]
#[validate(authenticated)]
pub struct Settings {
    pub cleanup_enabled: Option<bool>,
    #[validate(min_value(0), max_value(23))]
    pub cleanup_hour: Option<i64>,
    #[validate(min_value(1), max_value(10))]
    pub kept_versions: Option<i64>,
    pub cleanup_leftovers: Option<bool>,
    pub cleanup_untagged: Option<bool>,
    #[validate(min_value(1), max_value(365))]
    pub cleanup_untagged_days: Option<i64>,
    #[validate(min_value(0), max_value(23))]
    pub updates_hour: Option<i64>,
}

/// A container that asks for newer images.
#[derive(Serialize)]
struct Row {
    /// Its Compose service, or its name when the hub didn't start it.
    name: String,
    /// What its owner calls it.
    title: String,
    icon: Option<String>,
    /// None for one the hub didn't start.
    service: Option<Parent>,
    server: String,
    /// Why it can't be updated at this moment.
    busy: bool,
    #[serde(flatten)]
    standing: Standing,
}

#[derive(Serialize)]
struct Parent {
    uuid: String,
    name: String,
}

/// A machine that did not say what else runs on it.
#[derive(Serialize)]
struct Silent {
    server: String,
    error: String,
}

pub async fn show(hub: Section<Hub>) -> laravel::Result<Page> {
    let maintenance = Maintenance::current().await?;
    let timezone = hub.timezone().iana_name().unwrap_or("UTC").to_owned();
    let (rows, silent) = containers(&hub).await?;

    Ok(inertia::render(
        "Settings/Maintenance",
        props! {
            maintenance,
            timezone,
            containers => rows,
            silent,
            running => serde_json::json!({
                "cleanup": cleanups::is_running().await,
                "checks": image_updates::is_checking().await,
            }),
        },
    ))
}

async fn containers(hub: &Hub) -> laravel::Result<(Vec<Row>, Vec<Silent>)> {
    let displays = Displays::load().await?;
    let machines = Machine::all(hub).await?;
    let mut rows = Vec::new();
    let mut silent = Vec::new();

    for machine in &machines {
        let services = Service::query()
            .filter(Service::server_id.eq(machine.server_id().await?))
            .filter(Service::compose.like("%rizzy.update%"))
            .order_by(Service::name.asc())
            .get()
            .await?;
        for service in services {
            let busy = deploys::busy(&service).await?;
            for (name, standing) in image_updates::standings(&service).await? {
                let display = displays.in_service(&service.app_name, &name).unwrap_or_default();
                rows.push(Row {
                    title: display.name.unwrap_or_else(|| name.clone()),
                    icon: display.icon.or(display.logo),
                    name,
                    service: Some(Parent {
                        uuid: service.uuid.to_string(),
                        name: service.name.clone(),
                    }),
                    server: machine.name.clone(),
                    busy,
                    standing,
                });
            }
        }

        let Some(look) = image_updates::foreign_on(machine).await else {
            continue;
        };
        if let Some(error) = look.error {
            silent.push(Silent {
                server: machine.name.clone(),
                error,
            });
        }
        let checked_at: Timestamp = look.checked_at;
        rows.extend(look.containers.into_iter().map(|container| Row {
            title: container.name.clone(),
            name: container.name,
            icon: None,
            service: None,
            server: machine.name.clone(),
            busy: false,
            standing: Standing {
                state: container.state,
                image: Some(container.image),
                version: container.version,
                detail: container.detail,
                held_back: false,
                blocked: false,
                loses: None,
                checked_at: Some(checked_at),
            },
        }));
    }

    Ok((rows, silent))
}

pub async fn update(Valid(form): Valid<Settings>) -> laravel::Result<Redirect> {
    let mut maintenance = Maintenance::current().await?;
    update!(maintenance {
        cleanup_enabled: form.cleanup_enabled.unwrap_or(maintenance.cleanup_enabled),
        cleanup_hour: form.cleanup_hour.unwrap_or(maintenance.cleanup_hour),
        kept_versions: form.kept_versions.unwrap_or(maintenance.kept_versions),
        cleanup_leftovers: form.cleanup_leftovers.unwrap_or(maintenance.cleanup_leftovers),
        cleanup_untagged: form.cleanup_untagged.unwrap_or(maintenance.cleanup_untagged),
        cleanup_untagged_days: form.cleanup_untagged_days.unwrap_or(maintenance.cleanup_untagged_days),
        updates_hour: form.updates_hour.unwrap_or(maintenance.updates_hour),
    })
    .await?;
    inertia::flash("toast", "Saved.")?;

    Ok(Redirect::back())
}
