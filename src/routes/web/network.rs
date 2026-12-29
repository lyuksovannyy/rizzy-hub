//! WireGuard, proxies, local DNS and public DNS.

use laravel::prelude::*;

use crate::http::handlers::{
    dns_providers, dns_records, domains, hostnames, hosts, local_dns, lost_proxies, middleware_choices, middlewares,
    network_syncs, proxies, proxy_port_checks, proxy_routes, proxy_syncs, server_gateways, server_wireguards, zones,
};

pub fn routes(route: &mut Router) {
    route.get("/hosts", hosts::index);
    route.get("/hostnames", hostnames::index);
    route.get("/proxies", proxies::index);
    route.post("/proxies", proxies::store);
    route.put("/proxies/{proxy}", proxies::update);
    route.delete("/proxies/{proxy}", proxies::destroy);
    route.delete("/lost-proxies/{proxy}", lost_proxies::destroy);
    route.get("/proxies/{proxy}/port-checks", proxy_port_checks::index);
    route.post("/proxies/{proxy}/routes", proxy_routes::store);
    route.post("/proxies/{proxy}/syncs", proxy_syncs::store);
    route.get("/middlewares", middlewares::index);
    route.post("/middlewares", middlewares::store);
    route.put("/middlewares/{middleware}", middlewares::update);
    route.delete("/middlewares/{middleware}", middlewares::destroy);
    route.get("/middleware-choices", middleware_choices::index);
    route.get("/local-dns", local_dns::index);
    route.put("/local-dns/{proxy}", local_dns::update);
    route.post("/servers/{server}/wireguard", server_wireguards::store);
    route.put("/servers/{server}/gateway", server_gateways::update);
    route.post("/network/syncs", network_syncs::store);
    route.get("/domains", domains::index);
    route.post("/domains/providers", dns_providers::store);
    route.delete("/domains/providers/{dns_provider}", dns_providers::destroy);
    route.get("/domains/{dns_provider}/zones/{zone}", zones::show);
    route.post("/domains/{dns_provider}/zones/{zone}/records", dns_records::store);
    route.put(
        "/domains/{dns_provider}/zones/{zone}/records/{record}",
        dns_records::update,
    );
    route.delete(
        "/domains/{dns_provider}/zones/{zone}/records/{record}",
        dns_records::destroy,
    );
}
