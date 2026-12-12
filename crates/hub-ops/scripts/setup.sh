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
