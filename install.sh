#!/bin/sh
# Rizzy Hub installer for a Linux server with Podman.
#
#   curl -fsSL https://raw.githubusercontent.com/lyuksovannyy/rizzy-hub/main/install.sh | sh
#
# As root (a fresh server or VM): installs Podman if it's missing, creates the user `rizzy` with
# what rootless Podman needs, and installs the hub as that user. As a normal user: installs the hub
# for that user and never uses sudo; anything that needs root comes back as the exact command.
# Containers (Proxmox LXC and the like) aren't supported yet: use a VM.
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
HUB_ENV="$CONFIG_DIR/hub.env"
DB_ENV="$CONFIG_DIR/mariadb.env"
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

# Running the hub's containers inside an LXC container froze a Proxmox host's kernel in testing.
refuse_containers() {
    virt=$(systemd-detect-virt -c 2>/dev/null || true)
    [ -z "$virt" ] || [ "$virt" = none ] || fail "this is a container ($virt). Installing inside a container isn't supported yet:
use a virtual machine (on Proxmox: a VM, not a CT)."
}

# Pulling and unpacking the images on less than this swaps a small machine to a standstill.
check_memory() {
    total=$(awk '/^MemTotal:/ { print int($2 / 1024) }' /proc/meminfo)
    [ "$total" -ge "$MIN_MEMORY_MB" ] || [ -n "${RIZZY_SKIP_MEMORY_CHECK:-}" ] \
        || fail "this machine has ${total} MB of memory; the hub and its database need at least 2 GB.
Give it more memory, or set RIZZY_SKIP_MEMORY_CHECK=1 to try anyway."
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

# Requests through a published port reach the hub from its own Podman network. While that port only
# listens on localhost, whatever sends them is a proxy on this machine, so the hub may believe it
# about who the visitor is. On any other address visitors come the same way and could lie. Where the
# port listens can change later, so every run takes back what an earlier one wrote and looks again.
PROXY_MARK='# The proxy on this machine reaches the hub through this Podman network.'

trust_own_proxy() {
    forget_own_proxy
    ! grep -q '^HUB_TRUSTED_PROXIES=' "$HUB_ENV" || return 0
    ports=$(systemctl --user cat rizzy-hub.service 2>/dev/null | grep '^ExecStart=' | grep -Eo -- '(--publish|-p)[ =][^ ]+' || true)
    if [ -z "$ports" ] || printf '%s\n' "$ports" | grep -Evq '[ =]127\.0\.0\.1:'; then
        note "The hub's port is open beyond localhost, so it trusts no proxy: behind one, every visitor shows as the proxy."
        note "To change that, set HUB_TRUSTED_PROXIES in $HUB_ENV to the proxy's address."
        return 0
    fi
    systemctl --user start rizzy-network.service 2>/dev/null || true
    subnet=$(podman network inspect rizzy --format '{{(index .Subnets 0).Subnet}}' 2>/dev/null || true)
    case "$subnet" in
        */*) ;;
        *)
            warn "couldn't read the address of Podman's rizzy network. Behind a proxy every visitor will show as the proxy."
            return 0
            ;;
    esac
    printf '%s\n# Checked again on every run of install.sh. To set your own, delete these two comments.\nHUB_TRUSTED_PROXIES=%s\n' \
        "$PROXY_MARK" "$subnet" >>"$HUB_ENV"
}

# Drops the setting under PROXY_MARK. One without the mark is the owner's and stays.
forget_own_proxy() {
    grep -qxF "$PROXY_MARK" "$HUB_ENV" || return 0
    old_umask=$(umask)
    umask 077
    awk -v mark="$PROXY_MARK" '
        $0 == mark { ours = 1; next }
        ours && /^# Checked again on every run of install.sh/ { next }
        ours && /^HUB_TRUSTED_PROXIES=/ { ours = 0; next }
        { ours = 0; print }
    ' "$HUB_ENV" >"$HUB_ENV.new"
    mv "$HUB_ENV.new" "$HUB_ENV"
    umask "$old_umask"
}

start_services() {
    step "Starting Rizzy Hub"
    user=$(id -un)
    if [ "$(loginctl show-user "$user" -p Linger --value 2>/dev/null)" != yes ]; then
        loginctl enable-linger "$user" 2>/dev/null \
            || warn "couldn't keep the hub running after you log out or reboot. Run once: sudo loginctl enable-linger $user"
    fi

    systemctl --user daemon-reload
    systemctl --user enable --now podman.socket
    # Deployed services run with --restart always; this brings them back after a reboot.
    systemctl --user enable podman-restart.service 2>/dev/null \
        || warn "podman-restart.service isn't available, so deployed services won't come back after a reboot."

    if ! systemctl --user cat rizzy-hub.service >/dev/null 2>&1; then
        fail "systemd didn't pick up the Quadlet units. See why with:
    /usr/libexec/podman/quadlet -dryrun -user"
    fi
    trust_own_proxy
    systemctl --user restart rizzy-mariadb.service rizzy-hub.service rizzy-hub-scheduler.service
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
    journalctl --user -u rizzy-hub -n 50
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
    note "Logs:     journalctl --user -u rizzy-hub -f"
    note "Update:   run this installer again"
}

main() {
    [ "$(uname -s)" = Linux ] || fail "Rizzy Hub runs on Linux only."
    refuse_containers
    check_memory
    if [ "$(id -u)" -eq 0 ]; then
        bootstrap_as_root
        return
    fi
    check_host
    pull_image
    install_units
    write_settings
    start_services
    wait_for_hub
}

main "$@"
