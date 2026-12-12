//! The hub's WireGuard network as the database sees it: who the gateway is, which address and
//! key each server has, and the config each one should run.

use hub_ops::wireguard::{self, Gateway, KeyPair, Peer};
use laravel::model::update;

use crate::config::hub::Hub;
use crate::models::Server;

/// Gives a server its permanent network address and key pair, once.
pub async fn assign(hub: &Hub, server: &mut Server) -> laravel::Result<()> {
    let keys = KeyPair::load_or_create(&Server::wireguard_key_path(hub, server.id))
        .await
        .map_err(ops)?;

    if server.wireguard_ip().is_none() {
        let taken: Vec<_> = Server::query()
            .get()
            .await?
            .iter()
            .filter_map(Server::wireguard_ip)
            .collect();
        let address = wireguard::allocate(&taken)
            .ok_or_else(|| laravel::Error::msg("the WireGuard network is full (254 servers)"))?;
        update!(server {
            wg_address: Some(address.to_string())
        })
        .await?;
    }

    if server.wg_public_key.as_deref() != Some(keys.public.as_str()) {
        update!(server {
            wg_public_key: Some(keys.public)
        })
        .await?;
    }

    Ok(())
}

pub async fn gateway() -> laravel::Result<Option<Server>> {
    Server::query().filter(Server::wg_gateway.eq(true)).first().await
}

/// Pushes this server's config: the gateway gets every other server as a peer; everyone else
/// gets the gateway.
pub async fn apply(hub: &Hub, server: &Server, gateway: &Server) -> laravel::Result<String> {
    let config = config(hub, server, gateway).await?;

    wireguard::apply(&server.ssh(hub), &config).await.map_err(ops)
}

/// Re-applies every server's config, gateway first. Returns one line per server.
pub async fn sync(hub: &Hub) -> laravel::Result<Vec<String>> {
    let Some(gateway) = gateway().await? else {
        return Err(laravel::Error::msg("choose a gateway first"));
    };

    let mut servers = Server::query().order_by(Server::name.asc()).get().await?;
    servers.sort_by_key(|server| !server.wg_gateway);

    let mut report = Vec::new();
    for server in &servers {
        let line = match apply(hub, server, &gateway).await {
            Ok(output) => format!("{}: {output}", server.name),
            Err(error) => format!("{}: {error}", server.name),
        };
        report.push(line);
    }

    Ok(report)
}

async fn config(hub: &Hub, server: &Server, gateway: &Server) -> laravel::Result<String> {
    let keys = keys(hub, server).await?;
    let address = server
        .wireguard_ip()
        .ok_or_else(|| laravel::Error::msg(format!("{} has no WireGuard address yet", server.name)))?;

    if server.id == gateway.id {
        let others: Vec<Server> = Server::query()
            .filter(Server::id.ne(server.id))
            .order_by(Server::name.asc())
            .get()
            .await?;
        let peers: Vec<Peer> = others
            .iter()
            .filter_map(|other| {
                Some(Peer {
                    name: &other.name,
                    public_key: other.wg_public_key.as_deref()?,
                    address: other.wireguard_ip()?,
                })
            })
            .collect();

        return Ok(wireguard::gateway_config(&keys, address, &peers));
    }

    let public_key = gateway
        .wg_public_key
        .as_deref()
        .ok_or_else(|| laravel::Error::msg(format!("the gateway {} has no WireGuard key yet", gateway.name)))?;
    let endpoint = gateway.gateway_endpoint().map_err(ops)?;

    Ok(wireguard::spoke_config(
        &keys,
        address,
        &Gateway {
            public_key,
            endpoint: &endpoint,
        },
    ))
}

async fn keys(hub: &Hub, server: &Server) -> laravel::Result<KeyPair> {
    let path = Server::wireguard_key_path(hub, server.id);
    let private = tokio::fs::read_to_string(&path)
        .await
        .map_err(|_| laravel::Error::msg(format!("{} has no WireGuard key yet", server.name)))?;

    KeyPair::from_private(&private).map_err(ops)
}

fn ops(error: hub_ops::OpsError) -> laravel::Error {
    laravel::Error::msg(error.to_string())
}
