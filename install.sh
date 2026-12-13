#!/bin/sh
# Rizzy Hub installer for a Linux server with Podman.
#
#   curl -fsSL https://raw.githubusercontent.com/lyuksovannyy/rizzy-hub/main/install.sh | sh
#
# As root on a server or VM: installs Podman if it's missing, creates the user `rizzy` with what
# rootless Podman needs, and installs the hub as that user. As root inside a container (Proxmox
# LXC): installs the hub as root, because the container's root is already unprivileged on the host
# and rootless Podman would need host devices passed through. As a normal user: installs the hub
# for that user and never uses sudo; anything that needs root comes back as the exact command.
# Safe to run again: it pulls the newest image, refreshes the units and restarts the hub, and
# never touches existing settings or keys.
#
# Optional environment:
#   RIZZY_URL    the address your browser will use (default http://localhost:8000); new installs only
#   RIZZY_IMAGE  the hub image (default ghcr.io/lyuksovannyy/rizzy-hub:latest)
#   RIZZY_USER   the user a root install runs the hub as (default rizzy)
#
# Everything lives in a function called on the last line, so a download cut short runs nothing.

set -eu

IMAGE="${RIZZY_IMAGE:-ghcr.io/lyuksovannyy/rizzy-hub:latest}"
INSTALLER_URL="${RIZZY_INSTALLER_URL:-https://raw.githubusercontent.com/lyuksovannyy/rizzy-hub/main/install.sh}"
CONFIG_DIR="$HOME/.config/rizzy-hub"
QUADLET_DIR="$HOME/.config/containers/systemd"
SYSTEMCTL="systemctl --user"
JOURNALCTL="journalctl --user"
PORT=8000
MIN_MEMORY_MB=1800

step() { printf '\033[1;34m==>\033[0m %s\n' "$1"; }
note() { printf '    %s\n' "$1"; }
warn() { printf '\033[1;33mwarning:\033[0m %s\n' "$1" >&2; }
fail() {
    printf '\033[1;31mInstall stopped:\033[0m %s\n' "$1" >&2
    exit 1
}

# Minimal images (Debian's LXC templates, cloud images) often ship without curl.
install_packages() {
    packages=
    command -v podman >/dev/null 2>&1 || packages=" podman"
    command -v curl >/dev/null 2>&1 || packages="$packages curl"
    [ -n "$packages" ] || return 0
    step "Installing$packages"
    if command -v apt-get >/dev/null 2>&1; then
        # shellcheck disable=SC2086
        apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -y -q $packages
    elif command -v dnf >/dev/null 2>&1; then
        # shellcheck disable=SC2086
        dnf install -y $packages
    elif command -v pacman >/dev/null 2>&1; then
        # shellcheck disable=SC2086
        pacman -S --noconfirm --needed $packages
    elif command -v zypper >/dev/null 2>&1; then
        # shellcheck disable=SC2086
        zypper --non-interactive install $packages
    else
        fail "no known package manager here. Install$packages yourself (Podman 4.4 or newer), then run this again."
    fi
}

# Inside a container, root's Podman needs no host devices; rootless Podman needs /dev/net/tun.
in_container() {
    virt=$(systemd-detect-virt -c 2>/dev/null || true)
    [ -n "$virt" ] && [ "$virt" != none ]
}

use_system_podman() {
    CONFIG_DIR=/root/.config/rizzy-hub
    QUADLET_DIR=/etc/containers/systemd
    SYSTEMCTL=systemctl
    JOURNALCTL=journalctl
}

# Pulling and unpacking the images on less than this swaps a small machine to a standstill.
check_memory() {
    total=$(awk '/^MemTotal:/ { print int($2 / 1024) }' /proc/meminfo)
    [ "$total" -ge "$MIN_MEMORY_MB" ] || [ -n "${RIZZY_SKIP_MEMORY_CHECK:-}" ] \
        || fail "this machine has ${total} MB of memory; the hub and its database need at least 2 GB.
Give it more memory (Proxmox: pct set <id> -memory 2048), or set RIZZY_SKIP_MEMORY_CHECK=1 to try anyway."
}

# The first free range after every existing one, so two users never share IDs.
next_subid_start() {
    awk -F: 'BEGIN { end = 100000 } { if ($2 + $3 > end) end = $2 + $3 } END { print end }' "$1" 2>/dev/null || echo 100000
}

# Root only prepares the machine; the hub itself always runs rootless as $RIZZY_USER.
bootstrap_as_root() {
    user="${RIZZY_USER:-rizzy}"
    install_packages

    step "Preparing the user $user"
    if ! id "$user" >/dev/null 2>&1; then
        useradd -m -s /bin/bash "$user"
        note "Created $user. It has no password: log in with your SSH key, or set one with: passwd $user"
    fi
    grep -q "^$user:" /etc/subuid 2>/dev/null || usermod --add-subuids "$(next_subid_start /etc/subuid)-$(($(next_subid_start /etc/subuid) + 65535))" "$user"
    grep -q "^$user:" /etc/subgid 2>/dev/null || usermod --add-subgids "$(next_subid_start /etc/subgid)-$(($(next_subid_start /etc/subgid) + 65535))" "$user"
    loginctl enable-linger "$user"

    uid=$(id -u "$user")
    home=$(getent passwd "$user" | cut -d: -f6)
    tries=0
    until [ -S "/run/user/$uid/bus" ] || [ "$tries" -ge 30 ]; do
        tries=$((tries + 1))
        sleep 1
    done
    [ -S "/run/user/$uid/bus" ] || fail "systemd didn't start a user session for $user (no /run/user/$uid/bus)."

    step "Continuing as $user"
    cd /
    curl -fsSL "$INSTALLER_URL" | runuser -u "$user" -- env \
        HOME="$home" USER="$user" LOGNAME="$user" \
        XDG_RUNTIME_DIR="/run/user/$uid" DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uid/bus" \
        RIZZY_IMAGE="$IMAGE" RIZZY_URL="${RIZZY_URL:-}" RIZZY_INSTALLER_URL="$INSTALLER_URL" \
        sh
}

check_host() {
    step "Checking this machine"

    if ! command -v podman >/dev/null 2>&1; then
        fail "Podman isn't installed. Install it (version 4.4 or newer), or run this installer as root to do it for you:
    Debian/Ubuntu:  sudo apt install podman
    Fedora/RHEL:    sudo dnf install podman
    Arch:           sudo pacman -S podman
    openSUSE:       sudo zypper install podman"
    fi
    version=$(podman version --format '{{.Client.Version}}' 2>/dev/null || podman --version | sed 's/.* //')
    major=${version%%.*}
    minor=${version#*.}
    minor=${minor%%.*}
    if [ "$major" -lt 4 ] || { [ "$major" -eq 4 ] && [ "$minor" -lt 4 ]; }; then
        fail "Podman $version is too old: Quadlet needs 4.4 or newer (Debian 12 ships 4.3; use Debian 13, Ubuntu 24.04 or Fedora)."
    fi
    [ "$major" -ge 5 ] || warn "Podman $version works, but stopping deployed services cleanly needs 5.1 or newer."

    command -v systemctl >/dev/null 2>&1 || fail "systemd is needed to run the hub's units."
    check_memory
    command -v curl >/dev/null 2>&1 || fail "curl is needed to check that the hub started."
    [ "$SYSTEMCTL" = systemctl ] && return

    if in_container && [ ! -c /dev/net/tun ]; then
        fail "rootless Podman inside a container needs /dev/net/tun from the host. Run this installer as root
in the container instead: the hub then uses the container's own root Podman, which needs no host device."
    fi
    if ! systemctl --user show-environment >/dev/null 2>&1; then
        fail "there's no systemd user session for $(id -un). Log in as this user directly over SSH
(su and sudo -u don't start one). If that still fails, run once:
    sudo loginctl enable-linger $(id -un)"
    fi

    if ! grep -q "^$(id -un):" /etc/subuid 2>/dev/null; then
        fail "$(id -un) has no subordinate user IDs, which rootless Podman needs. Run once:
    sudo usermod --add-subuids 100000-165535 --add-subgids 100000-165535 $(id -un)"
    fi
}

pull_image() {
    step "Pulling $IMAGE"
    if ! podman pull "$IMAGE"; then
        fail "couldn't pull $IMAGE. If it says denied or unauthorized, the image isn't public yet."
    fi
}

install_units() {
    step "Installing the systemd units into $QUADLET_DIR"
    mkdir -p "$QUADLET_DIR"
    staging=$(mktemp -d)
    container=$(podman create "$IMAGE")
    podman cp "$container:/app/deploy/quadlet" "$staging/"
    podman rm "$container" >/dev/null
    for unit in "$staging"/quadlet/*; do
        sed "s|^Image=ghcr.io/lyuksovannyy/rizzy-hub:.*|Image=$IMAGE|" "$unit" >"$QUADLET_DIR/$(basename "$unit")"
    done
    rm -rf "$staging"
}

random_hex() {
    od -An -N24 -tx1 /dev/urandom | tr -d ' \n'
}

write_settings() {
    step "Settings in $CONFIG_DIR"
    if [ -f "$HUB_ENV" ] && [ -f "$DB_ENV" ]; then
        note "Kept the existing hub.env and mariadb.env (the key in hub.env decrypts your stored secrets)."
        [ -z "${RIZZY_URL:-}" ] || warn "RIZZY_URL is ignored on an existing install; edit APP_URL in $HUB_ENV instead."
        return
    fi
    if [ -f "$HUB_ENV" ] || [ -f "$DB_ENV" ]; then
        fail "only one of $HUB_ENV and $DB_ENV exists. They share the database password, so the installer won't
invent the other half. Restore the missing file from your backup."
    fi
    if podman volume exists rizzy-mariadb 2>/dev/null; then
        fail "the database volume rizzy-mariadb already exists, but its password ($DB_ENV) is gone.
Restore $CONFIG_DIR from your backup, or if that data is disposable:
    podman volume rm rizzy-mariadb"
    fi

    key=$(podman run --rm --network none "$IMAGE" rizzy-hub key:generate --show | tail -n 1)
    case "$key" in
        base64:?*) ;;
        *) fail "couldn't generate an app key (got: $key)." ;;
    esac
    password=$(random_hex)
    url="${RIZZY_URL:-http://localhost:$PORT}"

    mkdir -p "$CONFIG_DIR"
    chmod 700 "$CONFIG_DIR"
    old_umask=$(umask)
    umask 077
    cat >"$DB_ENV" <<EOF
MARIADB_DATABASE=rizzy
MARIADB_USER=rizzy
MARIADB_PASSWORD=$password
MARIADB_RANDOM_ROOT_PASSWORD=1
EOF
    cat >"$HUB_ENV" <<EOF
# Written by install.sh on $(date -u +%Y-%m-%d). Back this file up.
# APP_KEY decrypts every stored secret (SSH keys, S3 and DNS tokens): never change or lose it.
APP_KEY=$key
APP_URL=$url
LOG_CHANNEL=stderr
LOG_LEVEL=info
DB_CONNECTION=mariadb
DATABASE_URL=mariadb://rizzy:$password@rizzy-mariadb:3306/rizzy
SESSION_DRIVER=database
SESSION_LIFETIME=43200
CACHE_STORE=database
QUEUE_CONNECTION=database
MAIL_MAILER=log
HUB_DB_CONTAINER=rizzy-mariadb
EOF
    umask "$old_umask"
    note "Created hub.env with a new APP_KEY, and mariadb.env with a random database password."
}

start_services() {
    step "Starting Rizzy Hub"
    user=$(id -un)
    if [ "$SYSTEMCTL" != systemctl ] && [ "$(loginctl show-user "$user" -p Linger --value 2>/dev/null)" != yes ]; then
        loginctl enable-linger "$user" 2>/dev/null \
            || warn "couldn't keep the hub running after you log out or reboot. Run once: sudo loginctl enable-linger $user"
    fi

    $SYSTEMCTL daemon-reload
    $SYSTEMCTL enable --now podman.socket
    # Deployed services run with --restart always; this brings them back after a reboot.
    $SYSTEMCTL enable podman-restart.service 2>/dev/null \
        || warn "podman-restart.service isn't available, so deployed services won't come back after a reboot."

    if ! $SYSTEMCTL cat rizzy-hub.service >/dev/null 2>&1; then
        flag=-user
        [ "$SYSTEMCTL" != systemctl ] || flag=
        fail "systemd didn't pick up the Quadlet units. See why with:
    /usr/libexec/podman/quadlet -dryrun $flag"
    fi
    $SYSTEMCTL restart rizzy-mariadb.service rizzy-hub.service rizzy-hub-scheduler.service
}

wait_for_hub() {
    step "Waiting for the hub (the first start creates the database)"
    host=$(grep '^APP_URL=' "$HUB_ENV" | sed 's|^APP_URL=||; s|^[a-z]*://||; s|/.*||')
    url=$(grep '^APP_URL=' "$HUB_ENV" | sed 's|^APP_URL=||')
    status=000
    tries=0
    while [ "$tries" -lt 90 ]; do
        status=$(curl -s -o /dev/null -w '%{http_code}' -H "Host: $host" "http://127.0.0.1:$PORT/setup" || true)
        case "$status" in 200 | 302) break ;; esac
        tries=$((tries + 1))
        sleep 2
    done

    case "$status" in
        200)
            code=$(podman logs rizzy-hub 2>&1 | sed -n 's/.*first-run setup code: \([A-Z0-9]*\).*/\1/p' | tail -n 1)
            ;;
        302) code= ;;
        *)
            fail "the hub didn't answer within 3 minutes. Look at:
    $JOURNALCTL -u rizzy-hub -n 50
    podman logs rizzy-hub"
            ;;
    esac

    printf '\n\033[1;32mRizzy Hub is running.\033[0m\n\n'
    note "Open:        $url"
    if [ "$status" = 200 ]; then
        note "Setup code:  ${code:-(not found; run: podman logs rizzy-hub | grep 'setup code')}"
        note "             It creates the first account and changes whenever the hub restarts."
    else
        note "It already has an account, so there's no setup code."
    fi
    printf '\n'
    note "The hub listens on 127.0.0.1:$PORT only. From your own computer:"
    note "    ssh -L $PORT:127.0.0.1:$PORT <you>@<this server>"
    note "then open http://localhost:$PORT. For a real domain, put HTTPS in front and set APP_URL."
    note "Settings: $HUB_ENV (back it up)"
    note "Logs:     $JOURNALCTL -u rizzy-hub -f"
    note "Update:   run this installer again"
}

main() {
    [ "$(uname -s)" = Linux ] || fail "Rizzy Hub runs on Linux only."
    if [ "$(id -u)" -eq 0 ]; then
        check_memory
        if ! in_container; then
            bootstrap_as_root
            return
        fi
        install_packages
        use_system_podman
        step "Inside a container: installing as root, with the container's own Podman"
    fi
    HUB_ENV="$CONFIG_DIR/hub.env"
    DB_ENV="$CONFIG_DIR/mariadb.env"
    check_host
    pull_image
    install_units
    write_settings
    start_services
    wait_for_hub
}

main "$@"
