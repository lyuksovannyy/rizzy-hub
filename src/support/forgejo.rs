//! Forgejo's first admin. A fresh Forgejo makes whoever registers first its admin, so on a public
//! domain a stranger could win that race. The hub installs it with registration closed and makes
//! the admin itself once it answers.
//!
//! Forgejo's command takes a password only as an argument, which every process list on the
//! machine shows. So it makes one up and prints it, and the hub keeps that with the service's
//! other generated secrets.

use std::collections::BTreeMap;

use hub_ops::Containers;
use laravel::model::update;
use serde::Serialize;

use crate::config::hub::Hub;
use crate::models::{Service, User};
use crate::support::authentik_shell::{REFUSED, retry};
use crate::support::catalog::App;
use crate::support::{catalog, deploys};

const USERNAME: &str = "ADMIN_USERNAME";
const EMAIL: &str = "ADMIN_EMAIL";
/// Missing until the hub made the admin.
pub const PASSWORD: &str = "ADMIN_PASSWORD";

/// Names Forgejo keeps for its own pages that an email address may well start with.
const RESERVED: [&str; 7] = ["admin", "api", "ghost", "org", "repo", "user", "forgejo-actions"];

/// What a new install starts with: no registration, and the admin to make.
pub fn first_variables(user: &User) -> Vec<(&'static str, String)> {
    vec![
        (CLOSED, "true".to_owned()),
        (USERNAME, username_for(&user.email)),
        (EMAIL, user.email.clone()),
    ]
}

/// A username Forgejo takes, from the part of the address before the @.
pub fn username_for(email: &str) -> String {
    let local = email.split('@').next().unwrap_or_default();
    let words: Vec<&str> = local
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let name: String = words.join("-").to_ascii_lowercase().chars().take(40).collect();
    let name = name.trim_end_matches('-');

    if name.is_empty() || RESERVED.contains(&name) {
        "owner".to_owned()
    } else {
        name.to_owned()
    }
}

/// Whether the hub has yet to make this install's admin, which writes its password.
pub fn awaits_admin(service: &Service) -> bool {
    let variables = service.variables();

    [USERNAME, EMAIL].iter().all(|name| variables.contains_key(*name)) && !variables.contains_key(PASSWORD)
}

const CLOSED: &str = "DISABLE_REGISTRATION";

/// A Forgejo in which strangers can make themselves an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenRegistration {
    /// Its Compose file says so. Otherwise the file leaves it to Forgejo's own configuration.
    pub certain: bool,
    /// What closes it, as a line of the `place` it goes to.
    pub setting: &'static str,
    pub place: Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Environment,
    Compose,
}

/// Whether a service's Forgejo takes registrations, as its saved Compose file and environment have
/// it. `None` when it doesn't, or when there is no Forgejo to read about.
pub fn open_registration(service: &Service) -> Option<OpenRegistration> {
    let forgejo = catalog::find("forgejo")?;
    let stack = service.stack().ok()?;
    let container = stack.services.iter().find(|compose| forgejo.is_image(&compose.image))?;
    let setting = |name: &str| {
        container.env.iter().rev().find_map(|(key, value)| {
            let mut parts = key.splitn(3, "__");
            let is_it = ["FORGEJO", "GITEA"].contains(&parts.next()?)
                && parts.next()?.eq_ignore_ascii_case("service")
                && parts.next()? == name;
            is_it.then(|| is_true(value))
        })
    };
    let closed = setting(CLOSED);
    if closed == Some(true) || setting("ALLOW_ONLY_EXTERNAL_REGISTRATION") == Some(true) {
        return None;
    }

    let (setting, place) = match catalog::reads(&service.compose, CLOSED) {
        true => ("DISABLE_REGISTRATION=true", Place::Environment),
        false => ("FORGEJO__service__DISABLE_REGISTRATION: 'true'", Place::Compose),
    };
    Some(OpenRegistration {
        certain: closed.is_some(),
        setting,
        place,
    })
}

/// The words Forgejo's configuration takes for yes.
fn is_true(value: &str) -> bool {
    ["1", "t", "true", "y", "yes", "on"].contains(&value.trim().to_ascii_lowercase().as_str())
}

/// Runs after a successful deploy and makes the admin of an install that has none yet. Returns a
/// line for the deploy log.
pub async fn deployed(hub: &Hub, service: &Service) -> laravel::Result<Option<String>> {
    let variables = service.variables();
    let (Some(username), Some(email), None) = (variables.get(USERNAME), variables.get(EMAIL), variables.get(PASSWORD))
    else {
        return Ok(None);
    };
    let Some(forgejo) = catalog::find("forgejo").filter(|app| catalog::runs(service, app)) else {
        return Ok(None);
    };

    let containers = deploys::containers(service, hub).await?;
    let password = match create_admin(&containers, service, forgejo, username, email).await {
        Ok(password) => password,
        Err(error) => return Ok(Some(format!("! Forgejo admin: {error}"))),
    };

    let mut service = service.clone();
    service.refresh().await?;
    let env = catalog::with_variables(
        service.env.as_deref().map(String::as_str).unwrap_or_default(),
        &BTreeMap::from([(PASSWORD, password)]),
    );
    update!(service { env: Some(env) }).await?;

    Ok(Some(format!(
        "✓ Forgejo admin: {username} can sign in with {PASSWORD} from the environment."
    )))
}

async fn create_admin(
    containers: &Containers,
    service: &Service,
    forgejo: &App,
    username: &str,
    email: &str,
) -> Result<String, String> {
    let stack = service.stack().map_err(|e| e.to_string())?;
    let container = stack
        .services
        .iter()
        .find(|compose| forgejo.is_image(&compose.image))
        .map(|compose| stack.container_name(&compose.name))
        .ok_or("its Compose file has no Forgejo.")?;
    let command = [
        "forgejo",
        "admin",
        "user",
        "create",
        "--admin",
        "--username",
        username,
        "--email",
        email,
        "--random-password",
        "--random-password-length",
        "40",
        "--must-change-password=false",
    ];

    retry(|| async {
        let printed = containers
            .exec_in_as(&container, Some("git"), &command)
            .await
            .map_err(|error| refusal(&error.to_string(), username))?;
        password_in(&printed).ok_or_else(|| {
            format!(
                "{REFUSED} Forgejo made {username} but didn't print a password. {}",
                set_one(username)
            )
        })
    })
    .await
}

/// Why Forgejo didn't make the account. Only what waiting can't fix is marked as final.
fn refusal(error: &str, username: &str) -> String {
    let reason = error
        .lines()
        .find_map(|line| line.split_once("Command error: ").map(|(_, reason)| reason.trim()));

    match reason {
        Some(reason) if reason.contains("user already exists") => format!(
            "{REFUSED} there is an account called {username} already, and the hub doesn't know its password. {}",
            set_one(username)
        ),
        Some(reason)
            if ["already", "reserved", "invalid", "not allowed"]
                .iter()
                .any(|word| reason.contains(word)) =>
        {
            format!("{REFUSED} {reason}")
        }
        Some(reason) => reason.to_owned(),
        // What it printed may hold the password it made up, which has no place in a deploy log.
        None => error
            .lines()
            .filter(|line| !line.contains("random password"))
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn set_one(username: &str) -> String {
    format!("Set one with `forgejo admin user change-password --username {username}` in its container.")
}

fn password_in(printed: &str) -> Option<String> {
    let (_, rest) = printed.split_once("generated random password is '")?;
    let (password, _) = rest.split_once('\'')?;

    (!password.is_empty()).then(|| password.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_admin_gets_a_name_forgejo_takes() {
        assert_eq!(username_for("egor@example.test"), "egor");
        assert_eq!(username_for("Egor..L+git@example.test"), "egor-l-git");
        assert_eq!(username_for("admin@example.test"), "owner");
        assert_eq!(username_for("егор@example.test"), "owner");
    }

    /// Printed by Forgejo 17.0.
    #[test]
    fn the_password_is_read_from_what_forgejo_prints() {
        let printed = "generated random password is '0e5IcjlO21gm7pzQZa0TjrWvsflOKqBF'\n\
                       New user 'egor' has been successfully created!\n";

        assert_eq!(
            password_in(printed).as_deref(),
            Some("0e5IcjlO21gm7pzQZa0TjrWvsflOKqBF")
        );
        assert_eq!(password_in("New user 'egor' has been successfully created!"), None);
    }

    #[test]
    fn only_a_refusal_waiting_cannot_fix_is_final() {
        let failed = |reason: &str| {
            refusal(
                &format!("podman failed: Command error: CreateUser: {reason}\ngenerated random password is 'x'\n"),
                "egor",
            )
        };

        assert!(!failed("no such table: user").contains(REFUSED));
        assert!(failed("name is reserved [name: api]").contains(REFUSED));
        assert!(failed("user already exists [name: egor]").contains("change-password"));
        assert!(!failed("user already exists [name: egor]").contains("'x'"));
        assert_eq!(
            refusal("podman failed: timed out\ngenerated random password is 'x'", "egor"),
            "podman failed: timed out"
        );
    }
}
