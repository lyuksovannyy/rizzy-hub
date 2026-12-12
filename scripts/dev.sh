#!/bin/sh
# Starts the development pod: MariaDB plus the Debian dev container with this checkout mounted.
#   scripts/dev.sh          start (builds the dev image the first time)
#   scripts/dev.sh down     stop and remove the pod (the database volume stays)
set -eu

POD=rizzy-dev
cd "$(dirname "$0")/.."

if [ "${1:-}" = "down" ]; then
    podman pod rm --force "$POD"
    exit 0
fi

podman image exists rizzy-hub-dev || podman build -t rizzy-hub-dev -f Containerfile.dev .
[ -f .env ] || cp .env.example .env

podman pod exists "$POD" || podman pod create --name "$POD" -p 127.0.0.1:8000:8000 -p 127.0.0.1:5173:5173

podman container exists rizzy-dev-mariadb || podman run -d --pod "$POD" --name rizzy-dev-mariadb \
    -e MARIADB_DATABASE=rizzy -e MARIADB_USER=rizzy -e MARIADB_PASSWORD=rizzy -e MARIADB_RANDOM_ROOT_PASSWORD=1 \
    -v rizzy-dev-mariadb:/var/lib/mysql docker.io/library/mariadb:11

printf 'Waiting for MariaDB'
tries=0
until podman exec rizzy-dev-mariadb healthcheck.sh --connect >/dev/null 2>&1; do
    tries=$((tries + 1))
    [ "$tries" -lt 60 ] || { echo; echo "MariaDB didn't come up; see: podman logs rizzy-dev-mariadb" >&2; exit 1; }
    printf '.'
    sleep 1
done
echo

# npm run dev runs scripts/setup.sh first (packages, key, migrations)...
podman run -it --rm --pod "$POD" --name rizzy-dev-app \
    -e DB_CONNECTION=mariadb -e DATABASE_URL=mariadb://rizzy:rizzy@127.0.0.1:3306/rizzy \
    -v "$PWD":/app:Z \
    -v rizzy-dev-cargo:/usr/local/cargo/registry \
    -v rizzy-dev-target:/app/target \
    -v rizzy-dev-node:/app/node_modules \
    rizzy-hub-dev npm run dev
