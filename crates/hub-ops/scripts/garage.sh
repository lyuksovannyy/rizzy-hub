#!/bin/sh
# Installs one single-node Garage S3 server as a rootless Podman Quadlet for this user.
# Arguments: name port bind bucket access_key secret_key rpc_secret image
# An empty bind publishes the port on every address.
# Refuses to touch an instance that already exists, so its keys and data are never replaced.
set -eu

name=$1 port=$2 bind=$3 bucket=$4 access_key=$5 secret_key=$6 rpc_secret=$7 image=$8
publish="$port:3900"
[ -n "$bind" ] && publish="$bind:$publish"

dir="$HOME/.local/share/rizzy-hub/s3/$name"
unit="rizzy-s3-$name"
quadlet="$HOME/.config/containers/systemd/$unit.container"

command -v podman >/dev/null 2>&1 || { echo "error: Podman is not installed" >&2; exit 1; }
command -v systemctl >/dev/null 2>&1 || { echo "error: systemd is required to keep S3 running" >&2; exit 1; }

if [ -e "$dir" ] || [ -e "$quadlet" ]; then
    echo "error: an S3 server named $name already exists on this server. Pick another name, or remove it there first, with everything in it:" >&2
    echo "systemctl --user stop $unit; rm -rf $dir $quadlet; systemctl --user daemon-reload" >&2
    exit 1
fi

# Nothing in the new directory is worth keeping if the first start fails...
abandon() {
    systemctl --user stop "$unit.service" >/dev/null 2>&1 || true
    rm -f "$quadlet"
    rm -rf "$dir"
    systemctl --user daemon-reload >/dev/null 2>&1 || true
    exit 1
}

umask 077
mkdir -p "$dir/meta" "$dir/data" "$HOME/.config/containers/systemd"

cat > "$dir/garage.toml" <<EOF
metadata_dir = "/var/lib/garage/meta"
data_dir = "/var/lib/garage/data"
db_engine = "sqlite"
replication_factor = 1
rpc_bind_addr = "0.0.0.0:3901"
rpc_public_addr = "127.0.0.1:3901"
rpc_secret = "$rpc_secret"

[s3_api]
s3_region = "garage"
api_bind_addr = "0.0.0.0:3900"
EOF

cat > "$dir/garage.env" <<EOF
GARAGE_DEFAULT_ACCESS_KEY=$access_key
GARAGE_DEFAULT_SECRET_KEY=$secret_key
GARAGE_DEFAULT_BUCKET=$bucket
EOF

cat > "$quadlet" <<EOF
[Unit]
Description=Rizzy Hub S3 ($name)

[Container]
ContainerName=$unit
Image=$image
Exec=/garage server --single-node --default-bucket
PublishPort=$publish
Volume=$dir/garage.toml:/etc/garage.toml:ro,Z
Volume=$dir/meta:/var/lib/garage/meta:Z
Volume=$dir/data:/var/lib/garage/data:Z
EnvironmentFile=$dir/garage.env
Label=rizzy.managed=s3

[Service]
Restart=always
TimeoutStartSec=300

[Install]
WantedBy=default.target
EOF

systemctl --user daemon-reload
if ! systemctl --user start "$unit.service"; then
    journalctl --user -u "$unit.service" -n 20 --no-pager >&2 || true
    abandon
fi

tries=0
until podman exec "$unit" /garage bucket info "$bucket" >/dev/null 2>&1; do
    tries=$((tries + 1))
    if [ "$tries" -ge 30 ]; then
        podman logs --tail 20 "$unit" >&2 || true
        echo "error: Garage started but the $bucket bucket never appeared" >&2
        abandon
    fi
    sleep 1
done

echo "s3: $unit is serving bucket $bucket on $publish"
