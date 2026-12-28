use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::HeaderMap;
use axum::http::header::{HOST, ORIGIN};
use hub_ops::Containers;
use hub_ops::archive::HELPER_IMAGE;
use hub_ops::terminal::{self, Pty, Terminal};
use laravel::config::Section;
use laravel::prelude::*;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::config::hub::Hub;
use crate::models::Server;
use crate::support::machines::Machine;
use crate::support::unlock::{self, Ended, Lease};
use crate::support::volume_helpers::{self, Watch};

/// How long a browser gets to take the last words of a terminal that ended.
const GOODBYE: Duration = Duration::from_secs(2);

#[laravel::query]
pub struct TerminalSize {
    #[default = 24]
    #[validate(min_value(1), max_value(500))]
    pub rows: u32,
    #[default = 80]
    #[validate(min_value(1), max_value(1000))]
    pub cols: u32,
}

#[derive(Deserialize)]
struct Resize {
    rows: u16,
    cols: u16,
}

impl TerminalSize {
    fn rows(&self) -> u16 {
        u16::try_from(self.rows).unwrap_or(24)
    }

    fn cols(&self) -> u16 {
        u16::try_from(self.cols).unwrap_or(80)
    }
}

/// Upgrades to a WebSocket that carries a shell on the server: binary frames are terminal
/// bytes both ways, text frames from the browser are `{"rows","cols"}` resizes. Closing it
/// detaches from tmux; the session keeps running on the server.
pub async fn show(
    hub: Section<Hub>,
    session: Session,
    server: Server,
    Query(size): Query<TerminalSize>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> laravel::Result<Response> {
    let lease = admit(&headers, &session, &hub)?;
    let ssh = server.ssh(&hub);

    Ok(upgrade
        .on_upgrade(async move |socket| {
            let terminal = terminal::open(&ssh, size.rows(), size.cols());
            relay(socket, terminal, &lease, std::future::pending()).await;
        })
        .into_response())
}

/// The same for a shell in a container. That one has no tmux, so closing it ends it and what
/// was started in it.
pub async fn container(
    hub: Section<Hub>,
    session: Session,
    Params((server, name)): Params<(String, String)>,
    Query(size): Query<TerminalSize>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> laravel::Result<Response> {
    let lease = admit(&headers, &session, &hub)?;
    let machine = Machine::find(&server, &hub).await?;

    Ok(upgrade
        .on_upgrade(async move |mut socket| {
            match terminal::open_container(&machine.engine, &name, size.rows(), size.cols()) {
                Ok((terminal, shell)) => {
                    relay(socket, Ok(terminal), &lease, std::future::pending()).await;
                    // Fails when the container is gone, and the shell with it...
                    let _ = shell.hang_up().await;
                }
                Err(error) => say(&mut socket, &error.to_string()).await,
            }
        })
        .into_response())
}

/// The same for a shell on a volume, in a helper container that goes with the connection. It is
/// closed as soon as the hub needs the volume for itself, and says so.
pub async fn volume(
    hub: Section<Hub>,
    session: Session,
    Params((server, name)): Params<(String, String)>,
    Query(size): Query<TerminalSize>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> laravel::Result<Response> {
    let lease = admit(&headers, &session, &hub)?;
    let machine = Machine::find(&server, &hub).await?;
    let own = hub.containers();
    // A handshake that fails tells the browser nothing, so a refusal is said in the terminal...
    let opened = match volume_helpers::find(&machine, &name).await {
        Ok(volume) => match volume_helpers::ask_claims(&machine, &volume).await {
            Ok(claims) => match volume_helpers::work_on(&claims).await? {
                Some(work) => Err(format!("The hub is {work}. Open the terminal when it is done.")),
                None => Ok(Watch::on(claims)),
            },
            Err(error) => Err(error),
        },
        Err(closed) => Err(closed.words(&name, &machine)),
    };

    Ok(upgrade
        .on_upgrade(async move |mut socket| {
            let mut watch = match opened {
                Ok(watch) => watch,
                Err(reason) => return say(&mut socket, &reason).await,
            };
            let image = tokio::select! {
                image = shell_image(&mut socket, &machine, &own, &name) => Ok(image),
                _ = lease.ended() => return,
                work = watch.begun() => Err(closed_for(&work)),
            };
            let image = match image {
                Ok(image) => image,
                Err(reason) => return say(&mut socket, &reason).await,
            };
            // Fetching the image takes long enough for the hub to begin work on the volume, or for
            // somebody to delete it: the engine would make it again.
            if let Some(reason) = no_longer(&machine, &name, &watch).await {
                return say(&mut socket, &reason).await;
            }
            let shell = image.and_then(|image| {
                terminal::open_volume(&machine.engine, &name, &image, size.rows(), size.cols())
                    .map_err(|error| error.to_string())
            });
            match shell {
                Ok((terminal, shell)) => {
                    relay_volume(socket, terminal, &lease, watch).await;
                    if let Err(error) = shell.hang_up().await {
                        tracing::warn!(
                            "The terminal on the volume {name} may still run on {}: {error}",
                            machine.name
                        );
                    }
                }
                Err(reason) => say(&mut socket, &reason).await,
            }
        })
        .into_response())
}

/// Why a terminal on a volume that could be opened a while ago can't be opened now.
async fn no_longer(machine: &Machine, volume: &str, watch: &Watch) -> Option<String> {
    if let Err(closed) = volume_helpers::find(machine, volume).await {
        return Some(closed.words(volume, machine));
    }

    watch.now().await.map(|work| closed_for(&work))
}

/// The helper's image, or where that can't be had the image of a container that has the volume:
/// it is on the machine, and a shell is all it needs to have.
async fn shell_image(
    socket: &mut WebSocket,
    machine: &Machine,
    own: &Containers,
    volume: &str,
) -> Result<String, String> {
    if machine.engine.has_helper().await.map_err(|error| error.to_string())? {
        return Ok(HELPER_IMAGE.into());
    }
    let note = format!("Fetching the helper image for {}…\r\n", machine.name);
    let _ = socket.send(Message::Text(note.into())).await;
    let Err(refused) = machine.engine.ensure_helper(own).await else {
        return Ok(HELPER_IMAGE.into());
    };

    let containers = machine.engine.details().await.map_err(|error| error.to_string())?;
    let Some(user) = volume_helpers::users(volume, &containers).into_iter().next() else {
        return Err(format!(
            "The helper image could not be put on {}. {refused}",
            machine.name
        ));
    };
    let note = format!(
        "It could not be put on {}. This shell runs in the image of {}.\r\n",
        machine.name, user.name
    );
    let _ = socket.send(Message::Text(note.into())).await;

    Ok(machine.engine.runtime().image_reference(&user.image_id))
}

fn admit(headers: &HeaderMap, session: &Session, hub: &Hub) -> laravel::Result<Lease> {
    laravel::abort_unless(is_same_origin(headers), 403)?;

    unlock::lease(session, hub).ok_or_else(|| laravel::abort(403))
}

/// Cookies ride along on cross-site WebSocket handshakes, so the browser's Origin must be
/// this hub...
fn is_same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let Some(host) = headers.get(HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };

    origin
        .split_once("://")
        .is_some_and(|(_, origin_host)| origin_host.trim_end_matches('/') == host)
}

/// A terminal that could not be opened, and why.
async fn say(socket: &mut WebSocket, reason: &str) {
    let text = format!("\r\n{}\r\n", reason.replace('\n', "\r\n"));
    let _ = socket.send(Message::Text(text.into())).await;
}

/// Carries the terminal until either side ends, full access ends (Lock now, the idle timeout or
/// the hard cap), or `interrupted` says what else ended it.
async fn relay(
    mut socket: WebSocket,
    terminal: hub_ops::Result<Terminal>,
    lease: &Lease,
    interrupted: impl Future<Output = String>,
) {
    let terminal = match terminal {
        Ok(terminal) => terminal,
        Err(error) => return say(&mut socket, &error.to_string()).await,
    };
    let last_words = carry(&mut socket, terminal, lease, interrupted).await;
    close(socket, last_words).await;
}

/// `relay` for a volume. What ends its container from outside is the hub starting to work on the
/// volume, often before the watch has seen that itself.
async fn relay_volume(mut socket: WebSocket, terminal: Terminal, lease: &Lease, mut watch: Watch) {
    let last_words = carry(&mut socket, terminal, lease, async { closed_for(&watch.begun().await) }).await;
    let last_words = match last_words {
        Some(words) => Some(words),
        None => watch.now().await.map(|work| closed_for(&work)),
    };
    close(socket, last_words).await;
}

fn closed_for(work: &str) -> String {
    format!("The hub is {work}, so this terminal was closed.")
}

/// Passes everything both ways and returns why it ended, if not by itself.
async fn carry(
    socket: &mut WebSocket,
    terminal: Terminal,
    lease: &Lease,
    interrupted: impl Future<Output = String>,
) -> Option<String> {
    let Terminal { pty, mut child } = terminal;
    let last_words = tokio::select! {
        () = pump(socket, pty, lease) => None,
        ended = lease.ended() => Some(match ended {
            Ended::Locked => "Locked. Unlock again to reconnect.".to_owned(),
            Ended::Expired => "Full access ended. Unlock again to reconnect.".to_owned(),
        }),
        reason = interrupted => Some(reason),
    };
    // Before anything is sent: a browser that stopped reading would hold that up...
    let _ = child.kill().await;

    last_words
}

async fn close(mut socket: WebSocket, last_words: Option<String>) {
    let _ = tokio::time::timeout(GOODBYE, async {
        if let Some(text) = last_words {
            socket.send(Message::Text(format!("\r\n{text}\r\n").into())).await?;
        }
        socket.send(Message::Close(None)).await
    })
    .await;
}

/// Passes bytes both ways until either side ends.
async fn pump(socket: &mut WebSocket, pty: Pty, lease: &Lease) {
    let (mut output, mut input) = pty.into_split();
    let mut buffer = vec![0u8; 16 * 1024];

    loop {
        tokio::select! {
            read = output.read(&mut buffer) => match read {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if socket.send(Message::Binary(buffer[..n].to_vec().into())).await.is_err() {
                        break;
                    }
                }
            },
            message = socket.recv() => match message {
                Some(Ok(Message::Binary(bytes))) => {
                    lease.record_activity();
                    if input.write_all(&bytes).await.is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Text(text))) => {
                    if let Ok(size) = serde_json::from_str::<Resize>(&text) {
                        let _ = terminal::resize(&input, size.rows, size.cols);
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(origin: Option<&str>, host: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(HOST, host.parse().unwrap());
        if let Some(origin) = origin {
            headers.insert(ORIGIN, origin.parse().unwrap());
        }
        headers
    }

    #[test]
    fn only_the_hubs_own_pages_may_open_a_terminal() {
        assert!(is_same_origin(&headers(Some("https://hub.lan"), "hub.lan")));
        assert!(is_same_origin(&headers(
            Some("http://10.213.7.1:8000"),
            "10.213.7.1:8000"
        )));
        assert!(is_same_origin(&headers(None, "hub.lan")));
        assert!(!is_same_origin(&headers(Some("https://evil.example"), "hub.lan")));
        assert!(!is_same_origin(&headers(
            Some("https://hub.lan.evil.example"),
            "hub.lan"
        )));
    }
}
