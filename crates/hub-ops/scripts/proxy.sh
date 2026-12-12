#!/bin/sh
# Installs or updates the Rizzy Hub reverse proxy (Traefik) as a rootless Podman Quadlet.
# Arguments: image static_config dynamic_config
#        or: --remove
# Routes reload on their own; Traefik restarts only when its entry points (ports) change.
# Certificates live in $dir/acme and survive removal.
set -eu

unit=rizzy-proxy
dir="$HOME/.local/share/rizzy-hub/proxy"
quadlet="$HOME/.config/containers/systemd/$unit.container"

command -v systemctl >/dev/null 2>&1 || { echo "error: systemd is required to keep the proxy running" >&2; exit 1; }

if [ "${1:-}" = "--remove" ]; then
    systemctl --user stop "$unit.service" >/dev/null 2>&1 || true
    rm -f "$quadlet"
    systemctl --user daemon-reload
    echo "proxy: removed (certificates kept in $dir/acme)"
    exit 0
fi

image=$1 static=$2 dynamic=$3

command -v podman >/dev/null 2>&1 || { echo "error: Podman is not installed" >&2; exit 1; }

umask 077
mkdir -p "$dir/dynamic" "$dir/acme" "$HOME/.config/containers/systemd"
[ -e "$dir/acme/acme.json" ] || : > "$dir/acme/acme.json"
chmod 600 "$dir/acme/acme.json"

printf '%s\n' "$dynamic" > "$dir/dynamic/.routes.yml.new"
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
fi

if [ "$restart" = yes ] || ! systemctl --user is-active --quiet "$unit.service"; then
    if ! systemctl --user restart "$unit.service"; then
        journalctl --user -u "$unit.service" -n 20 --no-pager >&2 || true
        exit 1
    fi
    sleep 2
    if ! systemctl --user is-active --quiet "$unit.service"; then
        podman logs --tail 20 "$unit" >&2 || true
        echo "error: Traefik exited right after starting" >&2
        exit 1
    fi
    echo "proxy: Traefik (re)started"
else
    echo "proxy: routes updated"
fi
