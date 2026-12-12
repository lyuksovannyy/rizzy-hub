#!/bin/sh
# rizzy-wg: the only thing Rizzy Hub may run as root on this server.
# Installed by wireguard-bootstrap.sh; the hub's SSH user runs it with `sudo -n`.
# It manages one interface, "rizzy", and accepts no config key that runs commands.
set -eu

IFACE=rizzy
CONF=/etc/wireguard/$IFACE.conf

refuse() {
    echo "rizzy-wg: $1" >&2
    exit 2
}

validate() {
    if grep -Ev '^(\[Interface\]|\[Peer\]|#.*|(Address|ListenPort|PrivateKey|PublicKey|AllowedIPs|Endpoint|PersistentKeepalive) = [][A-Za-z0-9+/=.:,_-]+|)$' "$1" | grep -q .; then
        refuse "refused a config line that isn't an allowed WireGuard key"
    fi
    if grep '^ListenPort' "$1" | grep -Evq '^ListenPort = [0-9]{1,5}$'; then
        refuse "refused a ListenPort that isn't a number"
    fi
    [ "$(grep -c '^\[Interface\]$' "$1")" = 1 ] || refuse "expected exactly one [Interface] section"
}

# A gateway forwards between peers and opens its UDP port; the hub never sends these lines...
gateway_hooks() {
    awk -v port="$2" -v fw="$3" '
        { print }
        /^\[Interface\]$/ {
            print "PostUp = sysctl -q -w net.ipv4.ip_forward=1"
            if (fw == "yes") {
                print "PostUp = iptables -I FORWARD -i %i -o %i -j ACCEPT"
                print "PostUp = iptables -I INPUT -p udp --dport " port " -j ACCEPT"
                print "PostDown = iptables -D FORWARD -i %i -o %i -j ACCEPT || true"
                print "PostDown = iptables -D INPUT -p udp --dport " port " -j ACCEPT || true"
            }
        }' "$1"
}

case "${1:-}" in
    check)
        tmp=$(mktemp)
        trap 'rm -f "$tmp"' EXIT
        head -c 65536 > "$tmp"
        validate "$tmp"
        echo ok
        ;;
    apply)
        [ "$(id -u)" = 0 ] || refuse "run with sudo"
        tmp=$(mktemp)
        final=$(mktemp)
        stripped=$(mktemp)
        trap 'rm -f "$tmp" "$final" "$stripped"' EXIT
        head -c 65536 > "$tmp"
        validate "$tmp"

        port=$(sed -n 's/^ListenPort = //p' "$tmp")
        if [ -n "$port" ]; then
            fw=no
            command -v iptables >/dev/null 2>&1 && fw=yes
            gateway_hooks "$tmp" "$port" "$fw" > "$final"
        else
            cp "$tmp" "$final"
        fi

        before=$(grep -E '^(Address|ListenPort|PostUp) = ' "$CONF" 2>/dev/null || true)
        after=$(grep -E '^(Address|ListenPort|PostUp) = ' "$final")
        install -d -m 700 /etc/wireguard
        install -m 600 -o root -g root "$final" "$CONF"
        systemctl enable "wg-quick@$IFACE" >/dev/null 2>&1

        if ip link show "$IFACE" >/dev/null 2>&1 && [ "$before" = "$after" ]; then
            wg-quick strip "$IFACE" > "$stripped"
            wg syncconf "$IFACE" "$stripped"
            echo "wireguard: peers updated"
        else
            systemctl restart "wg-quick@$IFACE"
            echo "wireguard: interface (re)started"
        fi
        ;;
    status)
        if ip link show "$IFACE" >/dev/null 2>&1; then
            echo up
            wg show "$IFACE" latest-handshakes
        else
            echo down
        fi
        ;;
    down)
        [ "$(id -u)" = 0 ] || refuse "run with sudo"
        systemctl disable --now "wg-quick@$IFACE" >/dev/null 2>&1 || true
        rm -f "$CONF"
        echo "wireguard: removed"
        ;;
    *)
        refuse "usage: rizzy-wg check|apply|status|down"
        ;;
esac
