#!/bin/sh
# Rizzy Hub preflight. Read-only: it inspects the server and changes nothing.
# Output: one line per check, "check<TAB>key<TAB>ok|warn|fail<TAB>detail".
set -u

say() { printf 'check\t%s\t%s\t%s\n' "$1" "$2" "$3"; }
info() { printf 'info\t%s\t%s\n' "$1" "$2"; }

USER_NAME=$(id -un)
USER_ID=$(id -u)
info user "$USER_NAME"
info uid "$USER_ID"
info hostname "$(hostname 2>/dev/null || cat /etc/hostname 2>/dev/null)"

# The lowest port a program without root may open, which is what a rootless engine is held to.
[ -r /proc/sys/net/ipv4/ip_unprivileged_port_start ] && info port_start "$(cat /proc/sys/net/ipv4/ip_unprivileged_port_start)"

# The address the machine is known by on its own network: the source of its default route,
# never a WireGuard or container interface.
if command -v ip >/dev/null 2>&1; then
    device=$(ip -4 route show default 2>/dev/null | awk '$0 !~ / dev (wg|rizzy|docker|podman|cni|veth|br-)/ { for (i = 1; i < NF; i++) if ($i == "dev") { print $(i + 1); exit } }')
    if [ -n "$device" ]; then
        address=$(ip -4 -o addr show dev "$device" scope global 2>/dev/null | awk '{ sub(/\/.*/, "", $4); print $4; exit }')
        [ -n "$address" ] && info address "$address"
    fi
fi

if [ -r /etc/os-release ]; then
    . /etc/os-release
    info os_id "${ID:-unknown}"
    case "${ID:-} ${ID_LIKE:-}" in
        *debian*|*ubuntu*|*fedora*|*rhel*|*centos*|*arch*|*suse*|*alpine*)
            say os ok "${PRETTY_NAME:-$ID}" ;;
        *)
            say os warn "${PRETTY_NAME:-unknown} is untested" ;;
    esac
else
    say os fail "no /etc/os-release"
fi

if [ "$USER_ID" = "0" ]; then
    say user warn "connected as root; use a dedicated non-root user"
else
    say user ok "$USER_NAME (uid $USER_ID)"
fi

if command -v podman >/dev/null 2>&1; then
    version=$(podman version --format '{{.Client.Version}}' 2>/dev/null)
    major=${version%%.*}
    minor=${version#*.}
    minor=${minor%%.*}
    # `podman update --restart` is what keeps a stopped old container from coming back on its own.
    if [ "$major" -lt 5 ] 2>/dev/null || { [ "$major" -eq 5 ] && [ "$minor" -lt 1 ]; } 2>/dev/null; then
        say podman warn "Podman $major.$minor can't change how a container restarts; 5.1 can. A reboot in the middle of a deploy can start the old and the new container together."
    else
        say podman ok "$(podman --version 2>/dev/null)"
    fi
    # Without this program a network is made all the same, and names lead nowhere in it. Podman
    # before 4.6 doesn't answer.
    if names=$(podman info --format '{{.Host.NetworkBackend}} {{.Host.NetworkBackendInfo.DNS.Path}}' 2>/dev/null); then
        case "$names" in
            *" /"*) say names ok "containers find each other by name" ;;
            cni*) say names warn "containers can't find each other by name: the CNI plugin dnsname is not installed" ;;
            netavark*) say names warn "containers can't find each other by name: aardvark-dns is not installed" ;;
        esac
    fi
    # Where the hub itself listens, one line for each address. Nothing on a machine without it.
    podman port rizzy-hub 2>/dev/null | sed 's/.* -> //' | while read -r at; do info hub_listens "$at"; done
else
    say podman fail "Podman is not installed"
fi

if grep -q "^$USER_NAME:" /etc/subuid 2>/dev/null && grep -q "^$USER_NAME:" /etc/subgid 2>/dev/null; then
    say subids ok "subuid and subgid ranges present"
else
    say subids fail "no /etc/subuid or /etc/subgid entry for $USER_NAME"
fi

if command -v loginctl >/dev/null 2>&1; then
    if [ "$(loginctl show-user "$USER_NAME" --property=Linger --value 2>/dev/null)" = "yes" ]; then
        say linger ok "services survive logout and reboot"
    else
        say linger warn "linger is off; user services stop when you log out"
    fi
else
    say linger warn "no loginctl (systemd); containers will not restart on boot"
fi

if command -v systemctl >/dev/null 2>&1 && systemctl --user is-active podman.socket >/dev/null 2>&1; then
    say socket ok "podman.socket is active"
else
    say socket warn "podman.socket is not active"
fi

if ! command -v systemctl >/dev/null 2>&1; then
    say restart warn "no systemd; deployed services will not start after a reboot"
elif systemctl --user is-enabled podman-restart.service >/dev/null 2>&1; then
    say restart ok "deployed services start after a reboot"
else
    say restart warn "podman-restart.service is off; deployed services stay down after a reboot"
fi

# Rootless Podman runs container health checks from timers in the user's systemd session.
session=""
if [ -S "/run/user/$USER_ID/bus" ] && command -v systemctl >/dev/null 2>&1; then
    session=$(XDG_RUNTIME_DIR="/run/user/$USER_ID" systemctl --user is-system-running 2>/dev/null)
fi
case "$session" in
    running|degraded|starting|initializing|maintenance)
        say health ok "the user's systemd session runs container health checks" ;;
    *)
        say health warn "no systemd session for $USER_NAME; container health checks never run, so deploys that have one time out" ;;
esac

# The hub keeps only the checks of the runtime the server is set to.
if ! command -v docker >/dev/null 2>&1; then
    say docker fail "Docker is not installed"
elif ! docker_version=$(docker version --format '{{.Server.Version}}' 2>/dev/null); then
    say docker ok "$(docker --version 2>/dev/null)"
    say access fail "$USER_NAME can't reach the Docker daemon"
else
    if [ "${docker_version%%.*}" -ge 25 ] 2>/dev/null; then
        say docker ok "Docker $docker_version"
    else
        say docker fail "Docker $docker_version is too old; 25 or newer is needed"
    fi
    say access ok "$USER_NAME can run docker"
    # By its exit code: without a daemon it still prints "[]".
    if options=$(docker info --format '{{.SecurityOptions}}' 2>/dev/null); then
        case "$options" in
            *rootless*) info docker_mode rootless ;;
            *) info docker_mode root ;;
        esac
    fi
    if ! command -v systemctl >/dev/null 2>&1; then
        say boot warn "no systemd; check that Docker starts after a reboot"
    elif systemctl is-enabled docker.service >/dev/null 2>&1; then
        say boot ok "Docker and its containers start after a reboot"
    elif systemctl --user is-enabled docker.service >/dev/null 2>&1 \
        && [ "$(loginctl show-user "$USER_NAME" --property=Linger --value 2>/dev/null)" = "yes" ]; then
        say boot ok "rootless Docker and its containers start after a reboot"
    else
        say boot warn "Docker isn't enabled on boot; deployed services stay down after a reboot"
    fi
fi

if command -v tmux >/dev/null 2>&1; then
    say tmux ok "$(tmux -V 2>/dev/null)"
else
    say tmux warn "tmux is not installed; the web terminal won't survive closing its tab"
fi

if [ -d "$HOME/.config/containers/systemd" ]; then
    say quadlet ok "$HOME/.config/containers/systemd"
else
    say quadlet warn "Quadlet directory is missing"
fi

WG_HELPER=/usr/local/sbin/rizzy-wg
if [ ! -x "$WG_HELPER" ]; then
    say wireguard fail "WireGuard isn't installed for Rizzy Hub"
elif ! wg_status=$(sudo -n "$WG_HELPER" status 2>/dev/null); then
    say wireguard fail "$USER_NAME can't run $WG_HELPER with sudo"
elif [ "$(printf '%s\n' "$wg_status" | head -n 1)" != up ]; then
    say wireguard fail "installed, but not connected to the network"
else
    latest=$(printf '%s\n' "$wg_status" | awk 'NR > 1 && $2 > m { m = $2 } END { print m + 0 }')
    if [ "$latest" -eq 0 ]; then
        say wireguard warn "interface is up, no handshake yet"
    else
        age=$(( $(date +%s) - latest ))
        if [ "$age" -gt 180 ]; then
            say wireguard warn "last handshake ${age}s ago"
        else
            say wireguard ok "connected, last handshake ${age}s ago"
        fi
    fi
fi
