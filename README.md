# Rizzy Hub

A self-hosted personal hub: a browser startpage, your AI agents, and a small Podman control plane, behind one login and a second "unlock" step.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/lyuksovannyy/rizzy-hub/main/install.sh | sh
```

No curl yet (minimal Debian images)? `wget -qO- https://raw.githubusercontent.com/lyuksovannyy/rizzy-hub/main/install.sh | sh` works too, and as root the installer adds curl itself.

On a Linux server or VM with systemd and at least 2 GB of memory. Installing inside a container (Proxmox LXC and the like) isn't supported yet. As root it installs Podman if needed and creates a `rizzy` user to run the hub; as a normal user it installs for that user. It pulls the prebuilt image, writes `~/.config/rizzy-hub/hub.env` with a random `APP_KEY` and a MariaDB container with a random password, starts the hub, the database and the backup scheduler as systemd services, and prints the URL and the one-time setup code. Run it again to update; it never replaces existing settings or the key. Details in [Run it in production](#run-it-in-production-podman--quadlet).

> Prototype. Built on [Laravel for Rust](https://laravel.com/rust) `0.3.0`, which is a public beta. The version is pinned exactly in `Cargo.toml` on purpose.

## What it does

| Tier | How you get there | What you get |
| --- | --- | --- |
| Startpage | Log in once (the session lasts 30 days) | Search box, bookmarks, services found from container labels, this machine's load, memory and disk, remote server status, the hub's projects, service status and recent deploys (read-only), embedded Grafana panels |
| Full access | Unlock with your password, an authenticator code, or a passkey | Projects with Compose deploys, containers (local and remote) with logs and start/stop/restart, servers with auto setup, your T3 Code AI workspace, settings and accounts |

Full access locks again after **1 hour without activity**, after **12 hours** at most, when you click **Lock now**, or when the browser drops the session-only unlock cookie. Browsers that restore sessions keep that cookie, so the idle timer is the real guarantee. The badge in the top bar shows when you're unlocked and how long is left.

There is no separate unlock page. Click anything locked (a menu item with a lock, the **Locked** badge, a startpage widget's **Unlock** link) and the unlock dialog opens over the page you're on; after unlocking you land where you were going. Open a locked address directly (a bookmark, a reload, a new tab) and the page keeps its address, shows placeholders behind the same dialog, and loads for real once you unlock. Cancel it and you're back on the startpage.

The startpage shows its read-only widgets while locked too, with the hub's real numbers. Any widget that can show something private (notes, status, deploys, servers, bookmarks, panels and the rest, all but search and the clock) can be set to **Hide while locked** from its menu in customize mode; a servers widget can instead hide only its addresses, while locked or always. A hidden widget keeps its frame and title and shows a lock with an **Unlock** link, and the hub leaves its data out of the page entirely while locked. Customizing the startpage needs full access.

### Services on the startpage

Any container with a `rizzy.url` label shows up as a tile on the startpage. Homepage's labels work too.

```sh
podman run -d --label rizzy.url=http://grafana.lan:3000 --label rizzy.name=Grafana --label rizzy.group=Monitoring docker.io/grafana/grafana
```

### Remote servers

There is one connection method: SSH, as a non-root user that runs rootless Podman. LAN, Tailscale and WireGuard are just the network you choose. Each server's address is stored once, on the server record, and everything else refers to the server. When you move a server onto a WireGuard address later, you change it in one place.

1. **Servers → Add**. The hub creates an ed25519 key just for that server.
2. Run the one-line command it shows on the server, to add the key to `authorized_keys`.
3. **Check server** runs a read-only preflight over SSH (`crates/hub-ops/scripts/preflight.sh`). It checks the OS, the user, Podman, subuid/subgid, linger, the Podman socket, restart on boot and the Quadlet folder.
4. **Set up** runs `crates/hub-ops/scripts/setup.sh`. It's idempotent and unprivileged: it enables linger, `podman.socket`, `podman-restart.service` and the Quadlet folder for that user. It never installs packages, uses sudo, or touches sshd or firewalls. Anything that needs root comes back as the exact command for you to run.

The host key is pinned on first connect (`StrictHostKeyChecking=accept-new`), and a changed key is refused.

**Docker servers.** A remote server can run Docker instead of Podman; pick it under *Container runtime* when you add the server. This is the way onto machines where rootless Podman is awkward, such as a Proxmox LXC guest. The hub runs `docker` as the SSH user and still never uses sudo, so that user has to reach the daemon: put it in the `docker` group (which amounts to root on that machine) or run rootless Docker. Docker 25 or newer is needed; Debian 13 ships 26. The check lists what is missing with the command to fix it.

Deploys, managed databases, backups and restores, logs and the container list work as on Podman. Docker is for your own projects and containers. The hub's own parts (the reverse proxy and its DNS, the one-click S3) run on Podman only, so put those on a Podman server; services on a Docker server get their domains through that proxy. `build` works there too; the Dockerfile has to be inside its build context. Docker publishes ports past `ufw`; the hub binds them to the server's WireGuard address, so they are reachable over WireGuard only. The runtime of a server can be changed while nothing is deployed on it, and the hub's own machine always runs Podman.

### Projects and deploys

A **project** groups **services**. A service is one Compose file, deployed with Podman on one machine: this one, or a remote server you added. Deploy, redeploy, stop and remove each run in the background and write a step-by-step log you can watch on the service page. Container logs are one click away.

There is no `podman compose`: the hub reads the Compose file itself and runs one `podman run` per Compose service, on a network named after the service, where each container is reachable by its Compose name. Names are prefixed with the service's `app_name` (`blog-x1y2z3-web`), so two projects can both have a `web`.

Supported Compose keys: `image`, `command`, `entrypoint`, `environment`, `ports`, `volumes` (short and long form), `restart` (default `unless-stopped`), `depends_on` (list form: start order; long form: `condition: service_started`, `service_healthy` or `service_completed_successfully`, waited for before the dependent starts), `healthcheck` (`test` as a string, `CMD`, `CMD-SHELL` or `NONE`; `interval`, `timeout`, `retries`, `start_period`, `start_interval` (Docker servers only; Podman ignores it), `disable`; durations up to a day), `labels`, `working_dir`, `user`. `${VAR}`, `${VAR:-default}` and `${VAR:?error}` are filled from the service's environment box, which is stored encrypted. Other keys are ignored with a warning; relative bind mounts (`./data`) are refused.

`build` (a context path, or `context`, `dockerfile`, `args` and `target`) works for services that deploy from a Git repository. On every deploy the hub downloads the repository at the fetched commit with its own token, copies the files into a temporary Podman volume on the target server, runs `podman build --pull=newer` there and removes the copy. Paths are relative to the Compose file and can't leave the repository. Without `image`, the result is tagged `localhost/<app>-<service>:latest`. A pasted Compose file can't use `build`.

Volumes are listed per service: named volumes are the service's data (what backups will cover), host paths are flagged as never backed up. Removing a service keeps its named volumes unless you tick the box.

**Reboots.** Podman has no daemon, so after a reboot `podman-restart.service` (enabled by Set up, with linger) starts every container whose policy is `always`. That's why `restart: unless-stopped`, the default, runs as `--restart always`; Stop sets the policy to `no` so a stopped service stays stopped (Podman 5.1+; on older Podman it comes back after a reboot). `on-failure` and `no` don't come back after a reboot. For services on this machine, enable it yourself: `systemctl --user enable podman-restart.service`.

A deploy cut off by a hub restart is marked failed the next time its project or service is opened, so it doesn't block Deploy, Stop or Remove.

**Health checks.** A deploy succeeds only once every service with a `healthcheck` in its Compose file reports healthy, checked again at the end even if something already waited for it. A service that turns unhealthy, exits, or isn't healthy within its start period plus every retry (at most 10 minutes, the hub's cap) fails the deploy, and the log names it with the last check's output. An image's own `HEALTHCHECK` doesn't hold up a deploy unless a `depends_on: {condition: service_healthy}` refers to it; that wait gets the 10-minute cap. Nothing is rolled back: containers already replaced stay as they are, the unhealthy one included, and the error lists them. A `CMD` test runs through the image's `/bin/sh` on both engines (Docker's CLI only takes a shell line, and Podman 5.4 mishandles the list form), so it needs an image with a shell. Rootless Podman runs checks from the user's systemd session; Check server warns when that is missing (`health`), and without it every deploy with a check times out.

Known gaps: a `healthcheck` without a `test` (tuning only the image's own check) is ignored with a warning. Image builds work only for Git services (see `build` above).

A service page has tabs: **Overview** (containers, the last deploy's log, volumes), **Compose** (source, file and environment), **Domains**, **Databases**, **Backups** and **Deployments**. Remove sits in the `⋯` menu.

**Databases belong to services.** A database image in the Compose file (official `postgres`, `mariadb`, `mysql`, `mongo`, plus PostGIS/pgvector) is managed as soon as the file is saved or fetched, so backups dump it. Stopping that on its page is remembered, and **Manage it** turns it back on. **Add database** (PostgreSQL 18, MariaDB 11.8, MySQL 8.4, MongoDB 8.0) writes the block into the editor: a `db` service (then `db2`, …) with a pinned image, its volume, `DB_NAME`/`DB_USER`/`DB_PASSWORD` in the environment (never replacing a value already there, so an existing volume keeps its password), and `DATABASE_URL` in the app service's `environment`, in the form that section already uses. Comments and layout stay as written. Nothing is stored until **Save**. A file that comes from Git is changed in the repository instead. Creating standalone project databases is retired; ones made earlier keep running, keep their backups and are still listed on the project page.

### Apps

Grafana and Forgejo each have their own tab under **Apps** in the sidebar; Authentik lives on **SSO**. The tab lists every machine: where the app runs (status, project, link) and where it doesn't ("Grafana is not installed on nas", with **Install here**). A server that isn't on the WireGuard network yet can't take one. An install is an ordinary service with pinned images and fresh secrets, put in the `Apps` project; its database is adopted so the backups dump it. A service counts as an install by its image, so a Grafana you wrote yourself shows up on the tab too.

**SSO** sets up Authentik in one form: where it runs, an optional domain (recommended, since apps send the browser to it), and your admin account. Name, username and email come from your hub account; the password you type twice and the page checks it as you go. After the first deploy the hub creates that admin in Authentik's admins group, once, and then drops the password from the service's environment. The page then lists every Grafana and Forgejo with **Connect** / **Disconnect**, and offers to install the ones you don't have.

### AI

**AI** lists every server with its [T3 Code](https://github.com/pingdotgg/t3code) state, installed ones first. **Install** puts T3 Code (with Claude Code and Codex) on a server as an ordinary service in the `AI` project, bound to the server's WireGuard address and served over HTTPS on its `.internal` name. You sign in to Claude or ChatGPT inside T3 Code yourself, so the hub never sees vendor tokens. The first instance is the main one (**Make main** switches it). The hub links the main instance to every other one with T3 Code's linked environments (`t3 environment link`, full access), so the main instance's agents can work on every server. T3 Code sends link credentials only over HTTPS, so this needs a proxy on the Proxy page. **Open** signs the browser in with a one-time pairing link. A `.internal` address opens only from a device in WireGuard that trusts the hub's authority. Add a public or LAN domain to the service to open it from anywhere else.

## Run it for development

You need Rust 1.99+ and Node 22+. On a fresh clone:

```sh
npm run dev
```

That's the whole thing. Before starting, it runs `scripts/setup.sh --dev`, which installs npm packages, creates `.env` from `.env.example` (SQLite, so no database server is needed), generates `APP_KEY` and runs the migrations. Each step skips itself once it's done, so later runs go straight to starting the server, the queue worker and Vite.

Open http://localhost:8000. A fresh install asks for a one-time **setup code** to create the first account. It's printed in the terminal (`first-run setup code: ...`) when you first open the page.

- `npm run setup` prepares everything without starting, and also builds the frontend, so plain `cargo run` works afterwards.
- `cargo run` on an unprepared checkout stops with a list of what's missing (no `.env`, no key, unmigrated database, unbuilt frontend) instead of failing on the first request.
- To use MariaDB instead of SQLite, set `DB_CONNECTION=mariadb` and `DATABASE_URL=mariadb://user:pass@host:3306/db` in `.env`. If MariaDB isn't reachable, setup stops and says how to switch back.

### In Podman

```sh
scripts/dev.sh        # builds the Debian dev image, starts MariaDB + the app in a pod
scripts/dev.sh down   # removes the pod; the database volume stays
```

It waits for MariaDB, then runs the same `npm run dev` inside the container. The dev image has Rust, Node and [Blaze](https://github.com/indexable-inc/blaze). The server rebuilds through `blaze run` when Blaze is installed, and falls back to `cargo run` otherwise. Set `RIZZY_NO_BLAZE=1` to force Cargo.

## Run it in production (Podman + Quadlet)

[`install.sh`](install.sh) does all of this. It needs Podman 4.4 or newer (Debian 13, Ubuntu 24.04, Fedora; not Debian 12), systemd, and subordinate IDs for the user (it creates them when run as root). Set `RIZZY_URL` on the first install if the browser won't use `http://localhost:8000`; later, edit `APP_URL` in `hub.env`. The hub answers only that host name (anything else gets 400 Bad Request). `~/.config/rizzy-hub/` holds the key that decrypts every stored secret, so back it up. The image is `ghcr.io/lyuksovannyy/rizzy-hub:latest`, built by CI on every push to `main` (amd64 only).

By hand, from a checkout:

```sh
podman build -t ghcr.io/lyuksovannyy/rizzy-hub:latest .
mkdir -p ~/.config/containers/systemd ~/.config/rizzy-hub
cp deploy/quadlet/* ~/.config/containers/systemd/
# ~/.config/rizzy-hub/mariadb.env: MARIADB_DATABASE, MARIADB_USER, MARIADB_PASSWORD, MARIADB_RANDOM_ROOT_PASSWORD=1
# ~/.config/rizzy-hub/hub.env: APP_KEY, APP_URL, DB_CONNECTION=mariadb, DATABASE_URL=mariadb://user:pass@rizzy-mariadb:3306/db
systemctl --user enable --now podman.socket
systemctl --user enable podman-restart.service   # deployed services come back after a reboot
systemctl --user daemon-reload && systemctl --user start rizzy-hub rizzy-hub-scheduler
loginctl enable-linger "$USER"
```

The hub listens on `127.0.0.1:8000`. Reach it over Tailscale, WireGuard or a reverse proxy with HTTPS. Passkeys need HTTPS (or `localhost`), and `APP_URL` must be the address your browser uses. Don't expose it to the open internet.

`rizzy-hub-scheduler` runs `schedule:work`, which takes scheduled backups. Without it, only "Back up now" works.

## Backups

Every named volume a service's Compose file declares is backed up; host paths (bind mounts) and external volumes are not, and the service page says so. Backups need at least one S3 destination (`/s3`).

1. The service's running containers stop, each volume is exported (`podman volume export`) and gzipped onto the hub's disk under `HUB_DATA_DIR/backups`, and the containers start again. Downtime is the copy, not the upload.
2. The archives go to every destination, one after another in priority order. A backup counts once one destination holds it; each copy shows its own status.
3. After a good backup, backups older than the newest *Keep* are deleted from every destination.

The schedule is per service (daily by default, weekly, or off) with an hour of the night (03:00 by default) in the hub's timezone (`HUB_TIMEZONE`, else the machine's; the Quadlet units pass the host's with `Timezone=local`). The scheduler checks every 15 minutes and starts a backup within four hours after that hour; a night the hub was down is skipped, never caught up in the middle of the day. Restore downloads everything first, then removes the service's containers, replaces its volumes and deploys again, on the same or another server. To replace a machine: change the server's real address, authorize the hub's key, check it, connect WireGuard, then use **Restore all** on the server page.

### Managed databases

A project's own databases get the same schedule (daily at 03:00 by default) on their page. A backup is a dump taken with the engine's tool (`mariadb-dump`/`mysqldump --single-transaction`, `pg_dumpall`, `mongodump --archive --gzip`) while the database runs, so nothing stops. **Restore this backup** downloads the dump, removes the container and its data volume, starts the engine again so it initialises an empty volume with the same credentials, waits for it, and loads the dump. Everything written after the dump is gone. Databases found in a service's Compose file are dumped with that service's backups and restored with its volumes.

### The hub itself

Every night at `HUB_BACKUP_HOUR` (02:00) the hub backs up itself to every destination: its database (MariaDB through `HUB_DB_CONTAINER`, or SQLite), `HUB_DATA_DIR` (SSH keys, WireGuard keys, `known_hosts`) and its `APP_KEY`, which decrypts the S3 keys and service secrets stored in that database. The bundle is a gzipped tar encrypted with [age](https://age-encryption.org) to your **recovery key**. The hub keeps only the key's public half, so a stolen hub or a leaked bucket gives away nothing. Make the key on the **Backups** page. It is shown once.

**What you must keep, off this machine** (password manager or paper):

1. The recovery key (`AGE-SECRET-KEY-1…`). Lose it and the hub backups can't be opened by anyone, you included. Replacing it only covers backups made afterwards.
2. The restore sheet from the Backups page: each destination's endpoint, bucket and keys, and the command to run. Download it again whenever you change destinations. A hub-installed Garage's keys exist only in the hub's database, so without the sheet you can't reach that bucket.

### Restoring the hub

On the new machine, follow "Run it in production" up to, but not including, starting `rizzy-hub`. MariaDB must run (an empty one is fine). Put the recovery key in `~/recovery-key.txt`, then run the command from the restore sheet inside the hub image:

```sh
systemctl --user start rizzy-mariadb
podman run --rm -it --network rizzy \
  -v rizzy-hub-storage:/app/storage -v "$XDG_RUNTIME_DIR/podman/podman.sock:/run/podman/podman.sock" \
  -v ~/recovery-key.txt:/recovery-key.txt:ro -v ~/.config/rizzy-hub/hub.env:/hub.env \
  --env-file ~/.config/rizzy-hub/hub.env --security-opt label=disable \
  localhost/rizzy-hub rizzy-hub hub:restore --endpoint … --bucket … --region … --access-key … \
  --recovery-key-file /recovery-key.txt --env-file /hub.env
systemctl --user start rizzy-hub rizzy-hub-scheduler
```

It downloads the newest bundle (`rizzy-hub-self/latest`, or `--object`), restores `HUB_DATA_DIR`, loads the database and writes the old `APP_KEY` into `hub.env`. Then log in as before and use **Restore all** on each server whose machine was lost too. Without the hub at all, a bundle still opens by hand: `age -d -i recovery-key.txt hub-….tar.gz.age | tar xz`.

## Settings (`.env`)

| Variable | Default | Meaning |
| --- | --- | --- |
| `HUB_UNLOCK_IDLE_MINUTES` | `60` | Idle time before full access locks |
| `HUB_UNLOCK_MAX_HOURS` | `12` | Hard cap on one unlock |
| `HUB_DATA_DIR` | `storage/app/private` | SSH keys and `known_hosts` for remote servers |
| `HUB_T3_IMAGE` / `HUB_T3_VERSION` | `node:22-bookworm` / `0.1.16` | T3 Code image and pinned `t3` version for new installs |
| `HUB_TIMEZONE` | the machine's | Timezone of backup hours, such as `Europe/Berlin` |
| `HUB_DB_CONTAINER` | `rizzy-mariadb` | The container running the hub's own MariaDB, for the hub backup |
| `HUB_BACKUP_HOUR` / `HUB_BACKUP_KEEP` | `2` / `14` | When the hub backs itself up, and how many of those to keep |

## Layout

- `src/`: the Laravel for Rust app (routes, handlers, models, the unlock middleware in `src/http/middleware/unlock_gate.rs`, unlock logic in `src/support/unlock.rs`).
- `crates/hub-ops/`: Podman, SSH, host stats and the setup scripts. It does **not** depend on the framework, so a breaking beta release can't reach it. Commands are spawned with argument vectors. Container names are checked against Podman's character set before they're passed to a remote shell, and every remote argument is single-quoted.
- `resources/js/`: Inertia + React + Tailwind pages.
- `tests/`: route-tier walk (a login alone never reaches full access), unlock expiry, forged unlock cookie, the locked page leaking nothing, bookmark ownership.

## Known gaps (on purpose, for now)

- No deploys (Quadlet from git), secrets editor, web terminal or ops MCP server yet.
- Remote container logs and actions work. Remote services aren't on the startpage yet.
- Every account is an equal workspace with full access. That makes accounts a convenience, not a security boundary.
- SSH keys sit unencrypted on disk under `HUB_DATA_DIR` (mode 600).
