#!/bin/sh
# Rizzy Hub setup. Idempotent and unprivileged: running it twice changes nothing.
# It never installs packages, creates users, or touches sshd or firewalls.
set -u

mkdir -p "$HOME/.config/containers/systemd" && echo "quadlet: directory ready"

if command -v loginctl >/dev/null 2>&1; then
    loginctl enable-linger "$(id -un)" 2>/dev/null \
        && echo "linger: enabled" \
        || echo "linger: could not enable; run 'sudo loginctl enable-linger $(id -un)' once"
fi

if command -v podman >/dev/null 2>&1 && command -v systemctl >/dev/null 2>&1; then
    systemctl --user enable --now podman.socket >/dev/null 2>&1 \
        && echo "socket: podman.socket enabled" \
        || echo "socket: could not enable podman.socket (no user systemd session?)"
fi

# Podman has no daemon: after a reboot this unit is what starts containers with --restart always.
if command -v podman >/dev/null 2>&1 && command -v systemctl >/dev/null 2>&1; then
    systemctl --user enable podman-restart.service >/dev/null 2>&1 \
        && echo "restart: podman-restart.service enabled" \
        || echo "restart: could not enable podman-restart.service (Podman older than 4.2?)"
fi
