use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::HeaderMap;
use axum::http::header::{HOST, ORIGIN};
use hub_ops::terminal::{self, Pty, Terminal};
use laravel::config::Section;
use laravel::prelude::*;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::config::hub::Hub;
use crate::models::Server;
use crate::support::machines::Machine;
use crate::support::unlock::{self, Ended, Lease};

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
            relay(socket, terminal::open(&ssh, size.rows(), size.cols()), lease).await;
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
        .on_upgrade(async move |socket| {
            match terminal::open_container(&machine.engine, &name, size.rows(), size.cols()) {
                Ok((terminal, shell)) => {
                    relay(socket, Ok(terminal), lease).await;
                    // Fails when the container is gone, and the shell with it...
                    let _ = shell.hang_up().await;
                }
                Err(error) => relay(socket, Err(error), lease).await,
            }
        })
        .into_response())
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

/// Carries the terminal until either side ends or full access ends: Lock now, the idle timeout
/// or the hard cap.
async fn relay(mut socket: WebSocket, terminal: hub_ops::Result<Terminal>, lease: Lease) {
    let Terminal { pty, mut child } = match terminal {
        Ok(terminal) => terminal,
        Err(error) => {
            let _ = socket.send(Message::Text(format!("\r\n{error}\r\n").into())).await;
            return;
        }
    };

    let last_words = tokio::select! {
        () = pump(&mut socket, pty, &lease) => None,
        ended = lease.ended() => Some(match ended {
            Ended::Locked => "\r\nLocked. Unlock again to reconnect.\r\n",
            Ended::Expired => "\r\nFull access ended. Unlock again to reconnect.\r\n",
        }),
    };

    // Before anything is sent: a browser that stopped reading would hold that up...
    let _ = child.kill().await;
    let _ = tokio::time::timeout(GOODBYE, async {
        if let Some(text) = last_words {
            socket.send(Message::Text(text.into())).await?;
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
