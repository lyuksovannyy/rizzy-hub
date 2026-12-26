#!/bin/sh
# Takes away the Garage that garage.sh installed with this access key.
# Arguments: access_key data
# With data "keep", its files move aside, so the name is free for another install.
# Safe to run again after it was cut off.
set -eu

key=$1 data=$2
found=
for env in "$HOME"/.local/share/rizzy-hub/s3/*/garage.env; do
    # Files that were kept by an earlier run carry the key as well...
    case "$env" in *.removed-*/garage.env) continue ;; esac
    if [ -f "$env" ] && grep -Fxq "GARAGE_DEFAULT_ACCESS_KEY=$key" "$env"; then
        found=${env%/garage.env}
    fi
done
if [ -z "$found" ]; then
    echo "error: no Garage that the hub installed with this access key was found on this server" >&2
    exit 1
fi

unit="rizzy-s3-${found##*/}"
systemctl --user stop "$unit.service" >/dev/null 2>&1 || true
rm -f "$HOME/.config/containers/systemd/$unit.container"
systemctl --user daemon-reload
if podman container exists "$unit"; then
    podman rm --force "$unit" >/dev/null
fi

if [ "$data" = delete ]; then
    # Its key goes last: a run that was cut off finds it again by that.
    rm -rf "$found/data" "$found/meta"
    rm -rf "$found"
    echo "s3: $unit and its files are gone"
else
    kept="$found.removed-$(date +%Y%m%d%H%M%S)"
    mv "$found" "$kept"
    echo "$kept"
fi
