//! What stands in place of a container's raw name: the labels `rizzy.name` and `rizzy.icon`. For
//! the hub's own services they are read from the saved Compose file, so a change shows at once and
//! restarts nothing; for any other container from its labels.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use hub_ops::compose::{self, STACK_LABEL};
use hub_ops::{Display, Engine, labels};
use laravel::db;
use laravel::str::Uuid;
use sha2::{Digest, Sha256};

use crate::config::hub::Hub;
use crate::models::Service;
use crate::support::databases::{self, Links};
use crate::support::{catalog, container_icons, icons};

/// The displays of every service's containers, read once for a whole page.
#[derive(Default)]
pub struct Displays {
    /// By `app_name`.
    services: HashMap<String, Saved>,
}

struct Saved {
    file: Arc<ComposeFile>,
    /// Where a page draws the icons that are files from, for those the hub could read.
    pictures: HashMap<String, String>,
}

/// What a Compose file says about how its containers look.
#[derive(Default)]
struct ComposeFile {
    displays: BTreeMap<String, Display>,
    /// The logo of what a Compose service runs, for one without an icon of its own.
    brands: HashMap<String, String>,
    /// The catalog app it is.
    app: Option<&'static str>,
    /// Some of this depends on the service's variables.
    varies: bool,
}

impl Displays {
    pub async fn load() -> laravel::Result<Self> {
        let rows: Vec<(Uuid, String, String)> = db::table("services")
            .select(["uuid", "app_name", "compose"])
            .get()
            .await?;
        let mut files = ComposeFile::parsed(rows.iter().map(|(_, _, compose)| compose.as_str()));
        for ((uuid, _, _), file) in rows.iter().zip(&mut files) {
            if file.varies
                && let Some(service) = Service::query().filter(Service::uuid.eq(*uuid)).first().await?
            {
                *file = Arc::new(ComposeFile::parse(&service.compose, &variables(&service).await?));
            }
        }
        let config = laravel::config();
        let hub = config.section::<Hub>();
        let mut services = HashMap::new();
        for ((uuid, app_name, _), file) in rows.into_iter().zip(files) {
            let mut pictures = HashMap::new();
            for (name, display) in &file.displays {
                if display.icon.as_deref().is_some_and(container_icons::is_file)
                    && let Some(address) = container_icons::address(hub, uuid, name).await
                {
                    pictures.insert(name.clone(), address);
                }
            }
            services.insert(app_name, Saved { file, pictures });
        }

        Ok(Self { services })
    }

    /// The display of a container on any machine. The icon is one a page can draw: its own, else
    /// the logo of the database or catalog app it runs.
    pub fn of(&self, name: &str, image: &str, labels: &BTreeMap<String, String>) -> Display {
        // A deploy's new container stands beside the one it is about to replace. Under the same
        // name nobody could tell which is which...
        if is_on_trial(name) {
            return Display::default();
        }
        if let Some(display) = labels
            .get(STACK_LABEL)
            .and_then(|stack| self.in_service(stack, name.strip_prefix(stack.as_str())?.strip_prefix('-')?))
        {
            return display;
        }
        let Display { name, icon, .. } = Display::of(labels.iter().map(|(key, value)| (key.as_str(), value.as_str())));

        drawn(
            name,
            icon.filter(|icon| is_drawable(icon)),
            Engine::detect(image).map(brand),
        )
    }

    /// The display of a container of one of the hub's services, told by its raw name alone.
    /// `None` when it is none of theirs.
    pub fn named(&self, name: &str) -> Option<Display> {
        self.services
            .keys()
            .find_map(|app_name| self.in_service(app_name, name.strip_prefix(app_name.as_str())?.strip_prefix('-')?))
    }

    /// The display of a Compose service. `None` when its saved file has no such service.
    pub fn in_service(&self, app_name: &str, compose_service: &str) -> Option<Display> {
        let Saved { file, pictures } = self.services.get(app_name)?;
        let Display { name, icon, .. } = file.displays.get(compose_service)?.clone();
        let icon = icon
            .filter(|icon| is_drawable(icon))
            .or_else(|| pictures.get(compose_service).cloned());

        Some(drawn(name, icon, file.brands.get(compose_service).cloned()))
    }

    /// How the containers of a service would look once `text` were its saved Compose file and
    /// `env` everything it can read.
    pub async fn drafted(service: &Service, links: &Links, text: &str, env: &BTreeMap<String, String>) -> Self {
        let file = ComposeFile::parse(text, env);
        let saved = labels::displays_in(&service.compose, &links.with(service.variables()));
        let config = laravel::config();
        let hub = config.section::<Hub>();
        let mut pictures = HashMap::new();
        for (name, display) in &file.displays {
            let icon = display.icon.as_deref().filter(|icon| container_icons::is_file(icon));
            // The hub has the picture of the file that is saved, not of another one...
            let is_read = icon.is_some() && saved.get(name).and_then(|display| display.icon.as_deref()) == icon;
            if is_read && let Some(address) = container_icons::address(hub, service.uuid, name).await {
                pictures.insert(name.clone(), address);
            }
        }
        let saved = Saved {
            file: Arc::new(file),
            pictures,
        };

        Self {
            services: HashMap::from([(service.app_name.clone(), saved)]),
        }
    }

    /// What to call one container of a service where a sentence names it.
    pub fn part<'a>(&self, app_name: &str, container: &'a str) -> std::borrow::Cow<'a, str> {
        let Some(part) = container.strip_prefix(app_name).and_then(|rest| rest.strip_prefix('-')) else {
            return container.into();
        };

        match self.in_service(app_name, part).and_then(|display| display.name) {
            Some(name) => name.into(),
            None => part.into(),
        }
    }

    /// The logo of the catalog app a service is, as an icon value.
    pub fn app_brand(&self, app_name: &str) -> Option<String> {
        let app = self.services.get(app_name)?.file.app?;

        Some(format!("brand:{app}"))
    }
}

/// Everything a service's saved Compose file can read, its project's databases included.
pub async fn variables(service: &Service) -> laravel::Result<BTreeMap<String, String>> {
    Ok(databases::links(service).await?.with(service.variables()))
}

/// A container in a message that has to say which one it means: two services may both have a "Web".
pub fn called(name: &str, display: &Display) -> String {
    match &display.name {
        Some(shown) if shown != name => format!("{shown} ({name})"),
        _ => name.to_owned(),
    }
}

/// Made by a deploy that is still finding out whether the new version works.
pub fn is_on_trial(name: &str) -> bool {
    name.starts_with("next.") || name.starts_with("try.")
}

impl ComposeFile {
    fn parse(text: &str, env: &BTreeMap<String, String>) -> Self {
        let displays = labels::displays_in(text, env);
        let mut images = compose::images_by_service(text);
        // A variable in the tag alone doesn't change what it is.
        let named_by_variable = |image: &str| image.split(':').next().is_some_and(|name| name.contains('$'));
        let varies = labels::displays_vary(text) || images.iter().any(|(_, image)| named_by_variable(image));
        for (_, image) in &mut images {
            if let Ok(filled) = compose::interpolate(image, env, &mut Vec::new()) {
                *image = filled;
            }
        }
        let mut brands: HashMap<String, String> = images
            .iter()
            .filter_map(|(service, image)| Some((service.clone(), brand(Engine::detect(image)?))))
            .collect();
        // Authentik's worker runs the same image as its server, which the file names first.
        let app = catalog::APPS.iter().find_map(|app| {
            let (service, _) = images.iter().find(|(_, image)| app.is_image(image))?;
            brands.insert(service.clone(), format!("brand:{}", app.key));
            Some(app.key)
        });

        Self {
            displays,
            brands,
            app,
            varies,
        }
    }

    /// Every page that names a container needs all of them, and they seldom change: a text that
    /// was read before isn't read again. Without variables; those that need them are few.
    fn parsed<'a>(texts: impl Iterator<Item = &'a str>) -> Vec<Arc<Self>> {
        static READ: LazyLock<Mutex<HashMap<[u8; 32], Arc<ComposeFile>>>> = LazyLock::new(Mutex::default);

        let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);
        let files: Vec<([u8; 32], Arc<Self>)> = texts
            .map(|text| {
                let hash = Sha256::digest(text.as_bytes()).into();
                let file = read
                    .get(&hash)
                    .cloned()
                    .unwrap_or_else(|| Arc::new(Self::parse(text, &BTreeMap::new())));
                (hash, file)
            })
            .collect();
        // Only what is saved now is worth keeping...
        *read = files.iter().cloned().collect();

        files.into_iter().map(|(_, file)| file).collect()
    }
}

/// The logo of a database engine, as an icon value.
pub fn brand(engine: Engine) -> String {
    format!("brand:{}", engine.label().to_lowercase())
}

/// The logo is the icon of a container without one of its own, and stands in for one that a
/// browser can't load.
fn drawn(name: Option<String>, icon: Option<String>, logo: Option<String>) -> Display {
    match icon {
        Some(icon) => Display {
            name,
            logo: logo.filter(|logo| *logo != icon),
            icon: Some(icon),
        },
        None => Display {
            name,
            icon: logo,
            logo: None,
        },
    }
}

/// Whether a browser may try to draw it: one of `support::icons`' forms, or a bare name as
/// Homepage's labels hold it. Never a file, and never an address of the hub itself.
fn is_drawable(icon: &str) -> bool {
    !container_icons::is_file(icon) && (icons::check(icon, false).is_ok() || !icon.contains(['/', ':']))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn displays(compose: &str) -> Displays {
        let file = Arc::new(ComposeFile::parse(compose, &BTreeMap::new()));

        Displays {
            services: HashMap::from([(
                "wiki-ab12cd".to_owned(),
                Saved {
                    file,
                    pictures: HashMap::new(),
                },
            )]),
        }
    }

    fn labels(labels: &[(&str, &str)]) -> BTreeMap<String, String> {
        labels
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn shown(name: Option<&str>, icon: Option<&str>) -> Display {
        Display {
            name: name.map(str::to_owned),
            icon: icon.map(str::to_owned),
            logo: None,
        }
    }

    #[test]
    fn the_saved_file_speaks_for_a_services_containers() {
        let displays = displays(
            "services:\n  web:\n    image: nginx\n    labels: {rizzy.name: Shop, rizzy.icon: cart}\n  db:\n    image: postgres:${V}\n",
        );
        let stack = (STACK_LABEL, "wiki-ab12cd");
        let of = |name: &str, more: &[(&str, &str)]| displays.of(name, "nginx", &labels(&[&[stack], more].concat()));

        // The container still has the label of the last deploy.
        assert_eq!(
            of("wiki-ab12cd-web", &[("rizzy.name", "Old")]),
            shown(Some("Shop"), Some("cart"))
        );
        assert_eq!(of("wiki-ab12cd-db", &[]), shown(None, Some("brand:postgresql")));
        assert_eq!(
            of("wiki-ab12cd-gone", &[("rizzy.name", "Left over")]),
            shown(Some("Left over"), None)
        );
        assert_eq!(of("next.wiki-ab12cd-web", &[("rizzy.name", "Shop")]), shown(None, None));
        assert_eq!(displays.named("wiki-ab12cd-web").unwrap().name.as_deref(), Some("Shop"));
        assert_eq!(displays.named("wiki-ab12cd"), None);
        assert_eq!(displays.part("wiki-ab12cd", "wiki-ab12cd-web"), "Shop");
        assert_eq!(displays.part("wiki-ab12cd", "wiki-ab12cd-db"), "db");
    }

    #[test]
    fn a_foreign_container_speaks_for_itself() {
        let icon = |value: &str| {
            Displays::default()
                .of("plex", "plex", &labels(&[("rizzy.icon", value)]))
                .icon
        };

        for drawn in [
            "tv",
            "brand:plex",
            "https://example.com/a.png",
            "grafana.png",
            "si-plex",
        ] {
            assert_eq!(icon(drawn).as_deref(), Some(drawn));
        }
        // It has no service whose files the hub could read, and no icon leads into the hub.
        for refused in [
            "repo:icon.png",
            "container:/icon.png",
            "/container-icons/../logout",
            "javascript:alert(1)",
            "https://me:pass@example.com/a.png",
        ] {
            assert_eq!(icon(refused), None, "{refused}");
        }
        assert_eq!(
            Displays::default().of("db", "docker.io/library/mariadb:11", &BTreeMap::new()),
            shown(None, Some("brand:mariadb"))
        );
    }

    #[test]
    fn an_apps_logo_is_for_its_main_container() {
        let app = catalog::find("authentik").unwrap();
        let displays = displays(app.compose);

        let icon = |service| displays.in_service("wiki-ab12cd", service).unwrap().icon;
        assert_eq!(icon("server").as_deref(), Some("brand:authentik"));
        assert_eq!(icon("worker"), None);
        assert_eq!(icon("db").as_deref(), Some("brand:postgresql"));
        assert_eq!(displays.app_brand("wiki-ab12cd").as_deref(), Some("brand:authentik"));
    }

    #[test]
    fn the_logo_stands_by_for_an_icon_that_cannot_be_loaded() {
        const LINK: &str = "https://icons.lan/a.png";
        let displays = displays(
            "services:\n  web:\n    image: grafana/grafana:12\n    labels: {rizzy.icon: 'https://icons.lan/a.png'}\n  db:\n    image: postgres:18\n    labels: {rizzy.icon: 'brand:postgresql'}\n",
        );
        let of = |service| displays.in_service("wiki-ab12cd", service).unwrap();

        assert_eq!(of("web").icon.as_deref(), Some(LINK));
        assert_eq!(of("web").logo.as_deref(), Some("brand:grafana"));
        assert_eq!(of("db"), shown(None, Some("brand:postgresql")));

        let foreign = Displays::default().of("db", "postgres:18", &labels(&[("rizzy.icon", LINK)]));
        assert_eq!(foreign.icon.as_deref(), Some(LINK));
        assert_eq!(foreign.logo.as_deref(), Some("brand:postgresql"));
    }

    #[test]
    fn a_message_says_which_container_it_means() {
        assert_eq!(
            called("wiki-ab12cd-web", &shown(Some("Web"), None)),
            "Web (wiki-ab12cd-web)"
        );
        assert_eq!(called("plex", &shown(Some("plex"), None)), "plex");
        assert_eq!(called("plex", &shown(None, None)), "plex");
    }
}
