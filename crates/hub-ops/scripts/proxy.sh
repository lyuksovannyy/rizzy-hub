#!/bin/sh
# Installs or updates the Rizzy Hub reverse proxy (Traefik) as a rootless Podman Quadlet.
# Arguments: image static_config dynamic_config [dns_image corefile wireguard_hosts lan_hosts]
#        or: --remove
# Routes reload on their own; Traefik restarts only when its entry points (ports) change.
# Certificates live in $dir/acme and survive removal.
# With a DNS image, CoreDNS runs next to it as rizzy-dns; without one, rizzy-dns is removed.
set -eu

unit=rizzy-proxy
dns_unit=rizzy-dns
dir="$HOME/.local/share/rizzy-hub/proxy"
dns_dir="$HOME/.local/share/rizzy-hub/dns"
quadlet="$HOME/.config/containers/systemd/$unit.container"
dns_quadlet="$HOME/.config/containers/systemd/$dns_unit.container"

remove_dns() {
    [ -e "$dns_quadlet" ] || return 0
    systemctl --user stop "$dns_unit.service" >/dev/null 2>&1 || true
    rm -f "$dns_quadlet"
    systemctl --user daemon-reload
    echo "dns: removed"
}

start_unit() {
    if ! systemctl --user restart "$1.service"; then
        journalctl --user -u "$1.service" -n 20 --no-pager >&2 || true
        exit 1
    fi
    sleep 2
    if ! systemctl --user is-active --quiet "$1.service"; then
        podman logs --tail 20 "$1" >&2 || true
        echo "error: $1 exited right after starting" >&2
        exit 1
    fi
}

command -v systemctl >/dev/null 2>&1 || { echo "error: systemd is required to keep the proxy running" >&2; exit 1; }

if [ "${1:-}" = "--remove" ]; then
    systemctl --user stop "$unit.service" >/dev/null 2>&1 || true
    rm -f "$quadlet"
    systemctl --user daemon-reload
    remove_dns
    echo "proxy: removed (certificates kept in $dir/acme)"
    exit 0
fi

image=$1 static=$2 dynamic=$3 dns_image=${4:-} corefile=${5:-} wireguard_hosts=${6:-} lan_hosts=${7:-}

command -v podman >/dev/null 2>&1 || { echo "error: Podman is not installed" >&2; exit 1; }

umask 077
mkdir -p "$dir/dynamic" "$dir/acme" "$HOME/.config/containers/systemd"
[ -e "$dir/acme/acme.json" ] || : > "$dir/acme/acme.json"
chmod 600 "$dir/acme/acme.json"

printf '%s\n' "$dynamic" > "$dir/dynamic/.routes.yml.new"
# Passwords and keys came over stdin and waited for this: Traefik doesn't serve a route whose middleware
# it can't find, so both files change in one go.
[ ! -e "$dir/dynamic/.secrets.yml.next" ] || mv "$dir/dynamic/.secrets.yml.next" "$dir/dynamic/secrets.yml"
mv "$dir/dynamic/.routes.yml.new" "$dir/dynamic/routes.yml"

restart=no
if [ ! -e "$dir/traefik.yml" ] || [ "$(cat "$dir/traefik.yml")" != "$static" ]; then
    printf '%s\n' "$static" > "$dir/traefik.yml"
    restart=yes
fi

unit_text="[Unit]
Description=Rizzy Hub reverse proxy

[Container]
ContainerName=$unit
Image=$image
Network=host
Volume=$dir/traefik.yml:/etc/traefik/traefik.yml:ro,Z
Volume=$dir/dynamic:/etc/traefik/dynamic:ro,Z
Volume=$dir/acme:/etc/traefik/acme:Z
Label=rizzy.managed=proxy

[Service]
Restart=always
TimeoutStartSec=300

[Install]
WantedBy=default.target"

if [ ! -e "$quadlet" ] || [ "$(cat "$quadlet")" != "$unit_text" ]; then
    printf '%s\n' "$unit_text" > "$quadlet"
    systemctl --user daemon-reload
    restart=yes
elif ! systemctl --user cat "$unit.service" >/dev/null 2>&1; then
    # Written by an earlier push whose reload failed.
    systemctl --user daemon-reload
fi

if [ "$restart" = yes ] || ! systemctl --user is-active --quiet "$unit.service"; then
    start_unit "$unit"
    echo "proxy: Traefik (re)started"
else
    echo "proxy: routes updated"
fi

if [ -z "$dns_image" ]; then
    remove_dns
    exit 0
fi

# The hosts files sit in a mounted directory so CoreDNS sees each replacement and reloads it.
mkdir -p "$dns_dir/zone"
write_hosts() {
    printf '%s\n' "$2" > "$dns_dir/zone/.$1.new"
    mv "$dns_dir/zone/.$1.new" "$dns_dir/zone/$1"
}
write_hosts hosts-wireguard "$wireguard_hosts"
write_hosts hosts-lan "$lan_hosts"

dns_restart=no
if [ ! -e "$dns_dir/Corefile" ] || [ "$(cat "$dns_dir/Corefile")" != "$corefile" ]; then
    printf '%s\n' "$corefile" > "$dns_dir/Corefile"
    dns_restart=yes
fi

dns_text="[Unit]
Description=Rizzy Hub DNS server
After=$unit.service

[Container]
ContainerName=$dns_unit
Image=$dns_image
Network=host
Volume=$dns_dir/Corefile:/etc/coredns/Corefile:ro,Z
Volume=$dns_dir/zone:/etc/coredns/zone:ro,Z
User=0
Exec=-conf /etc/coredns/Corefile
Label=rizzy.managed=dns

[Service]
Restart=always
RestartSec=5
TimeoutStartSec=300

[Install]
WantedBy=default.target"

if [ ! -e "$dns_quadlet" ] || [ "$(cat "$dns_quadlet")" != "$dns_text" ]; then
    printf '%s\n' "$dns_text" > "$dns_quadlet"
    systemctl --user daemon-reload
    dns_restart=yes
elif ! systemctl --user cat "$dns_unit.service" >/dev/null 2>&1; then
    systemctl --user daemon-reload
fi

if [ "$dns_restart" = yes ] || ! systemctl --user is-active --quiet "$dns_unit.service"; then
    start_unit "$dns_unit"
    echo "dns: CoreDNS (re)started"
else
    echo "dns: names updated"
fi
# From before each side had its own.
rm -f "$dns_dir/zone/hosts"
