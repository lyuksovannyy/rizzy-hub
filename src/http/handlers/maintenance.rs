use laravel::config::Section;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::{Value, json};

use crate::config::hub::Hub;
use crate::models::{Maintenance, Service};
use crate::support::cleanups;
use crate::support::displays::Displays;
use crate::support::image_updates::{self, Standing};
use crate::support::looks::{self, AppIcons};
use crate::support::machines::{Busy, Machine};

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
    /// None for the hub's own machine.
    server: Option<Value>,
    /// Why it can't be updated at this moment.
    busy: bool,
    #[serde(flatten)]
    standing: Standing,
}

#[derive(Serialize)]
struct Parent {
    uuid: String,
    name: String,
    icon: Option<String>,
    color: Option<String>,
}

/// What a machine is called and how it looks.
#[derive(Serialize)]
struct Named {
    name: String,
    icon: Option<String>,
    color: Option<String>,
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
    let found = Machine::all(&hub).await?;
    let (rows, silent) = containers(&found).await?;
    let machines: Vec<Named> = found
        .into_iter()
        .map(|Machine { name, icon, color, .. }| Named { name, icon, color })
        .collect();

    Ok(inertia::render(
        "Settings/Maintenance",
        props! {
            maintenance,
            timezone,
            containers => rows,
            silent,
            machines,
            this_machine => looks::this_machine().await?,
            running => json!({
                "cleanup": cleanups::is_running().await,
                "checks": image_updates::is_checking().await,
            }),
        },
    ))
}

async fn containers(machines: &[Machine]) -> laravel::Result<(Vec<Row>, Vec<Silent>)> {
    let displays = Displays::load().await?;
    let app_icons = AppIcons::load().await?;
    let working = Busy::load().await?;
    let mut rows = Vec::new();
    let mut silent = Vec::new();

    for machine in machines {
        let server = (!machine.is_hub())
            .then(|| json!({ "uuid": machine.id, "name": machine.name, "icon": machine.icon, "color": machine.color }));
        let services = Service::query()
            .filter(Service::server_id.eq(machine.server_id().await?))
            .filter(Service::compose.like("%rizzy.update%"))
            .order_by(Service::name.asc())
            .get()
            .await?;
        for service in services {
            let busy = working.has(&service);
            for (name, standing) in image_updates::standings(&service).await? {
                let display = displays.in_service(&service.app_name, &name).unwrap_or_default();
                rows.push(Row {
                    title: display.name.unwrap_or_else(|| name.clone()),
                    icon: display.icon.or(display.logo),
                    name,
                    service: Some(Parent {
                        uuid: service.uuid.to_string(),
                        name: service.name.clone(),
                        icon: app_icons.or_own(service.id, service.icon.as_deref()).map(str::to_owned),
                        color: service.color.clone(),
                    }),
                    server: server.clone(),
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
            server: server.clone(),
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
