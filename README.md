# Rizzy Hub

A self-hosted personal hub: a browser startpage, your AI agents, and a small Podman control plane, behind one login and a second "unlock" step.

> Prototype. Built on [Laravel for Rust](https://laravel.com/rust) `0.3.0`, which is a public beta. The version is pinned exactly in `Cargo.toml` on purpose.

## What it does

| Tier | How you get there | What you get |
| --- | --- | --- |
| Startpage | Log in once (the session lasts 30 days) | Search box, bookmarks, services found from container labels, this machine's load, memory and disk, remote server status, embedded Grafana panels |
| Full access | Unlock with your password, an authenticator code, or a passkey | Projects with Compose deploys, containers (local and remote) with logs and start/stop/restart, servers with auto setup, your T3 Code AI workspace, settings and accounts |

Full access locks again after **1 hour without activity**, after **12 hours** at most, when you click **Lock now**, or when the browser drops the session-only unlock cookie. Browsers that restore sessions keep that cookie, so the idle timer is the real guarantee. An amber bar across the top shows when you're unlocked.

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

### Projects and deploys

A **project** groups **services**. A service is one Compose file, deployed with Podman on one machine: this one, or a remote server you added. Deploy, redeploy, stop and remove each run in the background and write a step-by-step log you can watch on the service page. Container logs are one click away.

There is no `podman compose`: the hub reads the Compose file itself and runs one `podman run` per Compose service, on a network named after the service, where each container is reachable by its Compose name. Names are prefixed with the service's `app_name` (`blog-x1y2z3-web`), so two projects can both have a `web`.

Supported Compose keys: `image`, `command`, `entrypoint`, `environment`, `ports`, `volumes` (short and long form), `restart` (default `unless-stopped`), `depends_on` (start order only), `labels`, `working_dir`, `user`. `${VAR}`, `${VAR:-default}` and `${VAR:?error}` are filled from the service's environment box, which is stored encrypted. Other keys are ignored with a warning; `build` and relative bind mounts (`./data`) are refused.

Volumes are listed per service: named volumes are the service's data (what backups will cover), host paths are flagged as never backed up. Removing a service keeps its named volumes unless you tick the box.

**Reboots.** Podman has no daemon, so after a reboot `podman-restart.service` (enabled by Set up, with linger) starts every container whose policy is `always`. That's why `restart: unless-stopped`, the default, runs as `--restart always`; Stop sets the policy to `no` so a stopped service stays stopped (Podman 5.1+; on older Podman it comes back after a reboot). `on-failure` and `no` don't come back after a reboot. For services on this machine, enable it yourself: `systemctl --user enable podman-restart.service`.

A deploy cut off by a hub restart is marked failed the next time its project or service is opened, so it doesn't block Deploy, Stop or Remove.

Known gaps: no health checks or `depends_on: condition`, no image builds.

### AI

**AI → Create and start** runs a `rizzy-t3-<account>` container with [T3 Code](https://github.com/pingdotgg/t3code), Claude Code and Codex inside. You sign in to Claude or ChatGPT there yourself, so the hub never sees vendor tokens. The container gets its own volumes. It gets no Podman socket and no host folders. Its port is published on `HUB_T3_BIND` (`127.0.0.1` by default). The page embeds it with the account's own token.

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

```sh
podman build -t rizzy-hub .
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

The schedule is per service (daily by default, weekly, or off); it's checked every 15 minutes and is due when no backup was attempted within the interval. Restore downloads everything first, then removes the service's containers, replaces its volumes and deploys again, on the same or another server. To replace a machine: change the server's real address, authorize the hub's key, check it, connect WireGuard, then use **Restore all** on the server page.

## Settings (`.env`)

| Variable | Default | Meaning |
| --- | --- | --- |
| `HUB_UNLOCK_IDLE_MINUTES` | `60` | Idle time before full access locks |
| `HUB_UNLOCK_MAX_HOURS` | `12` | Hard cap on one unlock |
| `HUB_DATA_DIR` | `storage/app/private` | SSH keys and `known_hosts` for remote servers |
| `HUB_T3_IMAGE` / `HUB_T3_VERSION` | `node:22-bookworm` / `0.1.16` | T3 Code container image and pinned `t3` version |
| `HUB_T3_PORT_BASE` / `HUB_T3_BIND` / `HUB_T3_PUBLIC_HOST` | `3780` / `127.0.0.1` / APP_URL's host | Where each account's T3 Code listens and how browsers reach it |

## Layout

- `src/`: the Laravel for Rust app (routes, handlers, models, the unlock middleware in `src/http/middleware/unlock_gate.rs`, unlock logic in `src/support/unlock.rs`).
- `crates/hub-ops/`: Podman, SSH, host stats and the setup scripts. It does **not** depend on the framework, so a breaking beta release can't reach it. Commands are spawned with argument vectors. Container names are checked against Podman's character set before they're passed to a remote shell, and every remote argument is single-quoted.
- `resources/js/`: Inertia + React + Tailwind pages.
- `tests/`: route-tier walk (a login alone never reaches full access), unlock expiry, forged unlock cookie, bookmark ownership.

## Known gaps (on purpose, for now)

- No deploys (Quadlet from git), secrets editor, web terminal or ops MCP server yet.
- Remote container logs and actions work. Remote services aren't on the startpage yet.
- Every account is an equal workspace with full access. That makes accounts a convenience, not a security boundary.
- SSH keys sit unencrypted on disk under `HUB_DATA_DIR` (mode 600).
