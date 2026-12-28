//! The icon and colour a person gives a project, a service or a server.

use std::collections::HashMap;

use laravel::db;
use serde_json::{Value, json};

use crate::models::{Project, Server};

/// Drawn as in `resources/css/app.css` (`--hue-*`). Red, amber and orange are left out: a name in
/// them reads as an alarm.
pub const COLORS: [&str; 7] = ["slate", "lime", "green", "teal", "blue", "violet", "pink"];

/// The brand of the catalog app the hub installed in each service, which stands in where nobody
/// chose an icon.
pub struct AppIcons(HashMap<u64, String>);

impl AppIcons {
    pub async fn load() -> laravel::Result<Self> {
        let installs: Vec<(u64, String)> = db::table("app_installs")
            .select(["service_id", "app_key"])
            .get()
            .await?;

        Ok(Self(
            installs
                .into_iter()
                .map(|(service, app)| (service, format!("brand:{app}")))
                .collect(),
        ))
    }

    pub fn of(&self, service_id: u64) -> Option<&str> {
        self.0.get(&service_id).map(String::as_str)
    }

    /// The icon to draw: the one somebody chose, else the app's.
    pub fn or_own<'a>(&'a self, service_id: u64, own: Option<&'a str>) -> Option<&'a str> {
        own.or_else(|| self.of(service_id))
    }
}

/// A server as a page names and links it.
pub fn machine(server: &Server) -> Value {
    json!({ "uuid": server.uuid, "name": server.name, "icon": server.icon, "color": server.color })
}

/// A project as a page names and links it.
pub fn project(project: &Project) -> Value {
    json!({ "uuid": project.uuid, "name": project.name, "icon": project.icon, "color": project.color })
}

/// How the hub's own machine looks, once it was added as a server. Whatever runs on it still has no
/// `server`, so links, filters and groups treat it as before.
pub async fn this_machine() -> laravel::Result<Option<Value>> {
    let server = Server::this_machine().await?;

    Ok(server.map(|server| json!({ "name": server.name, "icon": server.icon, "color": server.color })))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The browser's list and the style sheet name the same colours.
    #[test]
    fn the_page_offers_the_same_colours() {
        let quoted = COLORS.map(|color| format!("'{color}'")).join(", ");
        assert!(include_str!("../../resources/js/types/look.ts").contains(&format!("[{quoted}]")));

        let css = include_str!("../../resources/css/app.css");
        for color in COLORS {
            let themes = css.matches(&format!("    --hue-{color}: #")).count();
            assert_eq!(themes, 2, "{color} on the dark and the light theme");
        }
        assert_eq!(css.matches("    --hue-").count(), 2 * COLORS.len());
    }
}
