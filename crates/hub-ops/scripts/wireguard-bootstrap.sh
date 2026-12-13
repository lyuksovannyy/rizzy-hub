#!/bin/sh
# Rizzy Hub WireGuard bootstrap. Run once as root:
#     sudo sh wireguard-bootstrap.sh <ssh user>
# It installs wireguard-tools, tmux (for the hub's web terminal), the rizzy-wg helper below, and one sudoers rule that lets
# <ssh user> run that helper and nothing else as root. Running it again changes nothing new.
set -eu

USER_NAME="${1:?usage: sudo sh wireguard-bootstrap.sh <ssh user>}"

[ "$(id -u)" = 0 ] || { echo "wireguard: run this as root (sudo)" >&2; exit 1; }
id "$USER_NAME" >/dev/null 2>&1 || { echo "wireguard: no such user: $USER_NAME" >&2; exit 1; }
command -v systemctl >/dev/null 2>&1 || { echo "wireguard: systemd is required" >&2; exit 1; }

packages=""
command -v wg-quick >/dev/null 2>&1 || packages="wireguard-tools"
command -v visudo >/dev/null 2>&1 || packages="$packages sudo"
command -v tmux >/dev/null 2>&1 || packages="$packages tmux"
if [ -n "$packages" ]; then
    . /etc/os-release
    case "${ID:-} ${ID_LIKE:-}" in
        *debian*|*ubuntu*)
            apt-get update -q
            DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends $packages ;;
        *fedora*|*rhel*|*centos*) dnf install -y $packages ;;
        *arch*) pacman -Sy --noconfirm --needed $packages ;;
        *suse*) zypper --non-interactive install $packages ;;
        *) echo "wireguard: install $packages yourself, then run this again" >&2; exit 1 ;;
    esac
fi

cat > /usr/local/sbin/rizzy-wg.new <<'RIZZY_WG_HELPER'
@HELPER@
RIZZY_WG_HELPER
install -m 755 -o root -g root /usr/local/sbin/rizzy-wg.new /usr/local/sbin/rizzy-wg
rm -f /usr/local/sbin/rizzy-wg.new

rule=/etc/sudoers.d/rizzy-wg
printf '%s ALL=(root) NOPASSWD: /usr/local/sbin/rizzy-wg\n' "$USER_NAME" > "$rule.new"
chmod 440 "$rule.new"
visudo -cf "$rule.new" >/dev/null
mv "$rule.new" "$rule"

echo "wireguard: rizzy-wg installed; $USER_NAME may run it with sudo"
