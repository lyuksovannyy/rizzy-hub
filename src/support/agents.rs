//! Each account gets its own T3 Code container, which runs the vendors' own harnesses
//! (Claude Code, Codex) under that person's own sign-in. Nothing here relays model traffic.

use hub_ops::{Container, Podman, RunSpec};
use url::Url;

use crate::config::hub::Hub;
use crate::models::User;

const CONTAINER_PORT: u16 = 3773;

pub fn container_name(user: &User) -> String {
    format!("rizzy-t3-{}", user.id)
}

pub fn host_port(user: &User, hub: &Hub) -> u16 {
    hub.t3_port_base
        .saturating_add(u16::try_from(user.id).unwrap_or(u16::MAX))
}

/// The address a browser opens T3 Code at, carrying the account's token.
pub fn browser_url(user: &User, hub: &Hub) -> Option<String> {
    let token = user.t3_token.as_deref()?;
    let host = match &hub.t3_public_host {
        Some(host) => host.clone(),
        None => Url::parse(&laravel::config().app.url).ok()?.host_str()?.to_owned(),
    };

    Some(format!("http://{host}:{}/?token={token}", host_port(user, hub)))
}

pub async fn find(podman: &Podman, user: &User) -> hub_ops::Result<Option<Container>> {
    let name = container_name(user);

    Ok(podman.containers().await?.into_iter().find(|c| c.name == name))
}

pub fn spec(user: &User, token: &str, hub: &Hub) -> Result<RunSpec, String> {
    let version_ok = hub
        .t3_version
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    if !version_ok {
        return Err(format!("HUB_T3_VERSION `{}` is not a version", hub.t3_version));
    }

    let name = container_name(user);
    let install = format!(
        "npm install --global --no-fund --no-audit t3@{} @anthropic-ai/claude-code @openai/codex && exec t3",
        hub.t3_version
    );

    Ok(RunSpec {
        name: name.clone(),
        image: hub.t3_image.clone(),
        publish: vec![format!("{}:{}:{CONTAINER_PORT}", hub.t3_bind, host_port(user, hub))],
        env: vec![
            ("T3CODE_MODE".into(), "web".into()),
            ("T3CODE_HOST".into(), "0.0.0.0".into()),
            ("T3CODE_PORT".into(), CONTAINER_PORT.to_string()),
            ("T3CODE_NO_BROWSER".into(), "true".into()),
            ("T3CODE_AUTH_TOKEN".into(), token.to_owned()),
            ("T3CODE_STATE_DIR".into(), "/data/state".into()),
            ("HOME".into(), "/data/home".into()),
            ("NPM_CONFIG_PREFIX".into(), "/data/npm".into()),
            ("PATH".into(), "/data/npm/bin:/usr/local/bin:/usr/bin:/bin".into()),
        ],
        volumes: vec![format!("{name}:/data"), format!("{name}-workspace:/workspace")],
        labels: vec![
            ("rizzy.role".into(), "t3code".into()),
            ("rizzy.account".into(), user.id.to_string()),
        ],
        workdir: Some("/workspace".into()),
        command: vec!["sh".into(), "-c".into(), install],
    })
}
