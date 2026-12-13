#!/bin/sh
# rizzy-wg: the only thing Rizzy Hub may run as root on this server.
# Installed by wireguard-bootstrap.sh; the hub's SSH user runs it with `sudo -n`.
# It manages one interface, "rizzy", and accepts no config key that runs commands.
set -eu

IFACE=rizzy
CONF=/etc/wireguard/$IFACE.conf
PORTS=/etc/wireguard/rizzy.ports
CHAIN=RIZZY-PROXY
PORTS_UNIT=/etc/systemd/system/rizzy-proxy-ports.service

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

# Every machine accepts what arrives over the hub's network, so a default-drop firewall (ufw,
# a VPS image) doesn't hide its services from the others. A gateway also forwards between peers
# and opens its UDP port. The hub never sends these lines...
hooks() {
    awk -v port="$2" -v fw="$3" '
        { print }
        /^\[Interface\]$/ {
            if (port != "") print "PostUp = sysctl -q -w net.ipv4.ip_forward=1"
            if (fw == "yes") {
                print "PostUp = iptables -I INPUT -i %i -j ACCEPT"
                print "PostDown = iptables -D INPUT -i %i -j ACCEPT || true"
            }
            if (fw == "yes" && port != "") {
                print "PostUp = iptables -I FORWARD -i %i -o %i -j ACCEPT"
                print "PostUp = iptables -I INPUT -p udp --dport " port " -j ACCEPT"
                print "PostDown = iptables -D FORWARD -i %i -o %i -j ACCEPT || true"
                print "PostDown = iptables -D INPUT -p udp --dport " port " -j ACCEPT || true"
            }
        }' "$1"
}

# The reverse proxy's ports: one "tcp|udp <port>" per line, nothing else.
validate_ports() {
    if grep -Ev '^((tcp|udp) [0-9]{1,5}|)$' "$1" | grep -q .; then
        refuse "refused a port line that isn't \"tcp|udp <port>\""
    fi
    awk 'NF && ($2 < 1 || $2 > 65535) { bad = 1 } END { exit bad }' "$1" || refuse "refused a port outside 1-65535"
    [ "$(wc -l < "$1")" -le 128 ] || refuse "refused more than 128 ports"
}

# Lets the rootless proxy bind 80 and 443, and its lowest port when that's below 80 (53 for
# DNS, 25 for forwarded mail), and accepts its ports in a chain of our own, which is flushed
# and refilled each time so it never accumulates rules.
open_ports() {
    if [ -s "$PORTS" ]; then
        start=$(awk 'BEGIN { low = 80 } NF && $2 < low { low = $2 } END { print low }' "$PORTS")
        printf 'net.ipv4.ip_unprivileged_port_start = %s\n' "$start" > /etc/sysctl.d/60-rizzy-proxy.conf
        sysctl -q -w net.ipv4.ip_unprivileged_port_start="$start"
    elif [ -e /etc/sysctl.d/60-rizzy-proxy.conf ]; then
        rm -f /etc/sysctl.d/60-rizzy-proxy.conf
        sysctl -q -w net.ipv4.ip_unprivileged_port_start=1024
    fi

    if ! command -v iptables >/dev/null 2>&1; then
        echo "ports: no iptables here; open them in your provider's firewall if it has one"
        return
    fi
    iptables -N "$CHAIN" 2>/dev/null || true
    iptables -C INPUT -j "$CHAIN" 2>/dev/null || iptables -I INPUT -j "$CHAIN"
    iptables -F "$CHAIN"
    while read -r proto port; do
        [ -n "$proto" ] && iptables -A "$CHAIN" -p "$proto" --dport "$port" -j ACCEPT
    done < "$PORTS"
    echo "ports: open $(tr '\n' ' ' < "$PORTS")"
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
        fw=no
        command -v iptables >/dev/null 2>&1 && fw=yes
        hooks "$tmp" "$port" "$fw" > "$final"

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
    dns-check|low-ports-check)
        echo ok
        ;;
    ports-check)
        tmp=$(mktemp)
        trap 'rm -f "$tmp"' EXIT
        head -c 4096 > "$tmp"
        validate_ports "$tmp"
        echo ok
        ;;
    ports)
        [ "$(id -u)" = 0 ] || refuse "run with sudo"
        tmp=$(mktemp)
        trap 'rm -f "$tmp"' EXIT
        head -c 4096 > "$tmp"
        validate_ports "$tmp"
        install -d -m 700 /etc/wireguard
        install -m 600 -o root -g root "$tmp" "$PORTS"
        cat > "$PORTS_UNIT" <<UNIT
[Unit]
Description=Open the Rizzy Hub reverse proxy ports
After=network-pre.target netfilter-persistent.service ufw.service firewalld.service

[Service]
Type=oneshot
ExecStart=/usr/local/sbin/rizzy-wg ports-restore

[Install]
WantedBy=multi-user.target
UNIT
        systemctl daemon-reload
        systemctl enable rizzy-proxy-ports.service >/dev/null 2>&1
        open_ports
        ;;
    ports-restore)
        [ "$(id -u)" = 0 ] || refuse "run with sudo"
        [ -e "$PORTS" ] || exit 0
        validate_ports "$PORTS"
        open_ports
        ;;
    *)
        refuse "usage: rizzy-wg check|apply|status|down|ports|ports-check|ports-restore|dns-check|low-ports-check"
        ;;
esac
