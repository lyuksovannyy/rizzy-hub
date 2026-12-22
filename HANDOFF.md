# Handoff: state of Rizzy Hub (19 Dec 2026)

Read this first if you are an agent picking up the project cold. `AGENTS.md` has the coding rules, `README.md` explains features to users, and `PRODUCT.md` has the product and design brief. This file covers what those don't: what is finished, what is still open, and the decisions and traps that aren't obvious from the code.

Everything here was checked against `main` at `6670829` (15 Dec 2026). Where a claim was never tested on real hardware, it says so.

## What the project is

A self-hosted personal hub for one person, maybe a few accounts on a shared box. It combines three things:

1. **A browser startpage** (Home): widgets, search, bookmarks, read-only status. Available after a normal login; the hub's own numbers show there while locked too.
2. **A Dokploy-style control plane**: projects, Compose services, containers, remote servers, proxy, DNS, backups, databases, Git deploys, one-click apps. Available only after **unlocking**.
3. **AI through T3 Code**: the hub installs and pairs T3 Code instances; it does not run its own chat or agent loop.

The owner's previous attempt (`rizzy-harness`, archived) died of scope creep. Keep that in mind: small, working, daily-usable beats complete.

## Decisions the owner made (don't re-argue them)

- **Stack:** Laravel for Rust (`laravel-rust =0.3.0`, public beta, needs rustc 1.99+) + Inertia v3 + React + TypeScript + Tailwind. The version is pinned with `=`; upgrade only with the `upgrading-laravel-rust` skill.
- **Accounts:** a fresh install has one account; any account can register more. **No roles or permissions.**
- **Auth tiers:** guest → signed in (startpage, 30-day session) → unlocked (everything else). Unlock is password, TOTP or passkey. It expires after 1 h idle, 12 h max, on Lock now, or when the session-only cookie goes. Keep it simple; "not Google-level security" was his explicit ask.
- **Startpage privacy** (owner, 2026-12-21, reversing "hub data only once unlocked"): read-only widgets show real data to a locked session. Each widget but search and clock has `privacy` (`hidden` = all content while locked; servers also `addresses` = addresses while locked, `addresses_always`). While locked, `home::show` leaves out whatever only hidden widgets would show (`HomeWidget::reveals`: withheld when the layout has widgets of that kind and every one is hidden), including the subtitle's running count when every status widget is hidden. While locked, the `require_visible` route middleware refuses (403) every write to data whose widgets are all hidden: the note, bookmarks and bookmark groups (create, edit, delete), panels (create, delete). Bookmark and panel ids are UUIDv7, but group names are guessable ("General"), hence the guard. `PUT /home/widgets` is in the unlocked tier; the client opens customize mode only while unlocked and keeps a draft for the next unlock. The old `addresses: false` is read as `addresses_always` (`HomeWidget::normalized`, applied on read and on save).
- **Unlocking is a dialog, never a page** (owner, 2026-12-21). Clicking something locked opens it in place and goes to the target after unlocking. A locked page load keeps its URL and gets the `Locked` page (status 403: the app shell, skeletons, the dialog on top; the gated handler never runs); declining goes to `/`.
- **AI:** only through vendors' native, unmodified harnesses (T3 Code driving Codex / Claude Code etc.), so no provider ToS is broken. No hub-side chat layer. An API-key gateway is optional and not built.
- **Podman first, Docker per server.** The hub's own machine is always rootless Podman. Since 2026-12-20 a remote server may run Docker instead (the owner asked for it, mainly for Proxmox LXC guests): `servers.runtime` is `podman` or `docker`, and `hub_ops::Runtime` holds every difference between the two command lines. **The hub's own parts stay on Podman** (owner, 2026-12-20): the hub, its proxy and DNS, the one-click S3. Docker is for the user's projects and containers on a server; don't port the hub's own components to it.
- **Remote servers:** one method, SSH to a non-root user that runs rootless Podman, or that may run `docker`. A server's address lives only on its `servers` row.
- **WireGuard is mandatory for remote servers.** Hub-and-spoke: one gateway with an open UDP port, everyone else dials it. Each server keeps its `wg_address` (10.213.7.0/24) for life; apps address servers by it, never by the real IP. Node replacement = repoint the row's real address, the hub redoes setup and restores backups, the WG address stays.
- **The only root access** is `sudo -n /usr/local/sbin/rizzy-wg` (installed once by a bootstrap command the user runs). The helper must keep refusing config keys that run commands (`PostUp` etc.).
- **Reverse proxy:** Traefik only (OpenResty dropped). Reach is decided by the name, with no override: `.lan`/`.home` = LAN, `.internal` = WireGuard only, anything else = internet.
- **`.internal` names** look like `<project>-<service>-<hash6>.internal` (hash at the end, his choice), are stored once and never re-derived, and must never be resolvable from the LAN.
- **Published ports bind to the machine's WireGuard address by default.** Explicit host addresses in Compose are kept.
- **Outside proxy routes** take one target field: `ip:port`, or a name that defaults to 443/80.
- **DNS:** Cloudflare only. Hostinger/Namecheap are disabled placeholders in the picker; don't build them.
- **Backups** need an S3 destination; without one the option is greyed out. A same-machine S3 is allowed, with a data-loss warning. Multiple destinations run by priority and each gets a copy.
- **UUIDs, not numeric ids,** in every URL, form value and page prop. Use the ORM, not raw SQL.
- **Catalog apps** (Grafana, Forgejo, Authentik, T3 Code) live in their own tabs, not mixed into user projects. Installs land in an automatic "Apps" / "AI" project.
- **Every list is paginated** (`ui/Pagination`, `usePagination`). Use it for any new list.
- **Dropped, don't build or re-propose:** scheduled API token rotation; installing inside a container (Proxmox LXC) is unsupported.
- **Parked last:** Nextcloud-like features (files, task boards, mail). That is a second product.

## How the owner works

- Wants blunt, unsugarcoated critique. Push back on weak ideas.
- Standing permission: build from the backlog freely, "as a co-owner", and merge PRs yourself once CI is green. GitHub auto-merge is disabled on the repo, so merge through the API.
- Home/startpage follow-ups were pushed straight to `main` without PRs at his request. Other work went through PRs.
- After each push to `main`, the hub's test VM gets the new image (`ghcr.io/lyuksovannyy/rizzy-hub:latest`, built by `.github/workflows/image.yml`), then the user units `rizzy-hub.service` and `rizzy-hub-scheduler.service` restart. Never `podman system prune` there.
- He allows free use of his test domain and his two test nodes. On his VPS, don't touch the mail server. Ask before anything irreversible on his machines (deleting partitions, data).

## Layout in one screen

- `src/routes/web.rs`: three route tiers (`guest`, `signed_in`, `full_access` behind `unlocked()`). `tests/route_tiers.rs` must list every GET/POST path of the unlocked tier.
- Unlock flow: `src/http/middleware/unlock_gate.rs` refuses a locked request (GET page → `Locked` page at 403; Inertia form → 303 back with the `unlock.prompt` flash; JSON, WebSocket and other methods → plain 403). `POST /unlock` takes `to` (followed only if it is a local path, see `unlock::destination`) and `reload` (the locked page asks for a full load). The dialog is `components/UnlockDialog.tsx`, mounted by `AppLayout`; `lib/unlock.ts` opens it (`requestUnlock`, `unlockFirst` on locked links). Shared props `unlockMethods` (passkeys/TOTP, queried only while locked) and `unlockPrompt` feed it. Running out of unlock: `useUnlocked()` counts down to `unlockedUntil` on the server's clock (shared prop `now`), and `AppLayout` reloads the page's props 2 s after the deadline (never earlier: a request to an unlocked page would push it). Home also stops feeding withheld kinds into search and the subtitle right away, by the server's `reveals` rule. History: Lock now, gate refusals and the first request after an unlock runs out (`forget_expired_unlock`, web group) send `clearHistory`, so Back refetches instead of showing unlocked props. That only works where history is encrypted (https, localhost); over plain http on a LAN address the props sit unencrypted in the browser's history state, and Back can still show them until the next request.
- `src/support/`: the real logic. `deploys.rs`, `backups.rs`, `hub_backups.rs`, `databases.rs`, `proxies.rs`, `certificates.rs`, `network.rs` (WireGuard), `catalog.rs`, `authentik.rs`, `agents.rs` (T3 Code), `git.rs`, `dns.rs`, `s3.rs`, `proxy_logs.rs`, `unlock.rs`, `colors.rs`.
- `crates/hub-ops/`: Podman, SSH, Compose parsing, WireGuard, Traefik, Garage, terminal pty, shell scripts. **Must never import `laravel`.** Build commands as argument vectors, never shell strings from user input.
- `src/console/mod.rs`: the scheduler (due-backup check every 15 min, cert renewal at 04:30, hourly T3 relinking). Runs as its own Quadlet unit in production.
- `resources/catalog/*.yml`: Compose templates for catalog apps, pulled in with `include_str!`.
- `resources/js/components/ui/`: shared components (Button, Dialog, Menu, PageHeader, Pagination, Tabs, CodeEditor, Time, CopyBlock, Icon…). `resources/js/components/home/`: the Home widget grid.
- Page chrome (owner, 2026-12-22): every page sits in one column, `max-w-7xl` with the same gutters, set only in `AppLayout`; no page breaks out of it (not the terminal, logs or the DNS table either), and Home's widget grid spans it (cells take the column's width and a square cell's height). The top bar shows a breadcrumb (`components/Breadcrumb.tsx`): `AppLayout` derives the section (sidebar entry, its icon, and the tab inside Network/Backups/Settings) from the URL, and pages pass the rest as `crumbs` (last one without `href` = the current page; `title` stays the document title). More than three nested crumbs, a bar too narrow for the trail, or a phone fold the middle into a "…" menu; on a phone the section icon opens that menu. Page titles show their icon bare at 44px (`PAGE_ICON_SIZE`), its outline held at 1.75px by `.page-icon` in `app.css`, and there are no "back to …" links: the breadcrumb is the way up.
- `deploy/quadlet/` + `install.sh` + `Containerfile`: production install. `Containerfile.dev` + `scripts/`: dev.

## Running and checking

- Dev: `npm run dev` (runs `scripts/setup.sh` first: `npm ci`, `.env` from `.env.example` = SQLite, key, migrate). Use this, not `cargo run`, on a fresh clone. Without `.env` the DB defaults to Postgres and nothing works.
- Before every push: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`, `npm run check`, `npm run types:check`. CI runs the same plus `npm run build`.
- Test machine needs: rustc 1.99+ (`rustup update stable`), `openssh-client` (tests call `ssh-keygen`), and `wireguard-tools` for the server tests. Podman for the ignored real-Podman tests in `crates/hub-ops/tests/`.
- Known flaky test: `tests/git.rs` `a_signed_push_to_the_branch_redeploys_from_the_new_commit` (5 s deadline) on slow machines. Re-run before assuming a regression.
- To look at the UI without real servers: run the hub, then insert rows into SQLite for servers/proxies/backups. Docker Hub rate-limits; `mirror.gcr.io/library/<image>` works for pulls.

## Finished (all merged to `main`)

Prototype and auth (PR 1), WireGuard on every server (2), projects and Compose deploys (3), Cloudflare DNS panel (4), one-command first run (5), S3 destinations + one-click Garage (6), deploys survive reboots (7), Traefik proxy + HTTP-01 certs + service domains + raw TCP/UDP (8), managed databases (9), scheduled backups + restore (10), hub machine on WireGuard (11), one-click Grafana/Forgejo/Authentik (12), deploy from GitHub/Forgejo (13), hub self-backup with a recovery key (14), one-line installer + GHCR image (15/16), LAN and WireGuard-only domains with a hub CA, CoreDNS and wildcard certs (21), outside proxy routes (22), UUIDs in URLs (24), web SSH terminal over tmux (28), T3 Code per server with automatic pairing (31, 46), `build:` from Git (41), Authentik SSO for Grafana/Forgejo + forward-auth domain guards (43, 49), proxy access logs in Grafana via Loki (48), Dokploy-style IA: app tabs, project grid, service tabs, databases inside services, pagination everywhere (47, 50, 51), appearance settings (33, 35), the Dokploy panel look from the owner's Claude Design file (58, 59, 60), the Home widget grid and customize mode (34, 55, 62 and direct commits up to `6670829`).

## Open work

Nothing is in progress right now. In rough priority:

1. **Real-hardware verification.** This is the biggest risk. Most features were tested only with fakes, local binaries or a sandbox. Never verified for real: a two-machine WireGuard tunnel through a gateway, Traefik on a real VPS + home pair, Let's Encrypt DNS-01 wildcards, catalog apps on real Podman (Authentik SSO, the Forgejo login source, Grafana OAuth), T3 Code pairing behind real Traefik, `build:` rootless over SSH, a real GitHub/Forgejo webhook deploy, hub restore on a real systemd host. Some of this was exercised on the owner's test VM in mid-December; assume the rest is unproven.
2. **Home and customize mode** (`resources/js/pages/Home.tsx`, `components/home/`). Built: free grid (48×32 cells, positions as 0–1 fractions, twin logic in `components/home/grid.ts` and `src/models/home_widget.rs`, keep both in sync), overlaps refused, right-click widget menu, repeatable widgets with their own settings, customize as a browser draft (`localStorage` key `rizzy:home-draft:{user id}`; the old unscoped key is deleted on load; Save drops the draft only when the answer carries the `saved: layout` flash, so a save refused while locked keeps it) with Reset/Cancel/Save, search engine per search widget (its menu shows each engine's own icon from `GET /search-engines/{engine}/icon`: fetched from a fixed list of addresses in `src/support/engine_icons.rs`, bitmaps only, kept 30 days under `data_dir/engine-icons`), a title toggle on every titled widget, clock options (own greetings with `{full_name}`, `{first_name}`, `{last_name}`, `{email}`; 12/24-hour; seconds; date), servers widget order (A to Z, newest, oldest, own order) and its privacy choice, per-widget "Hide while locked", the hub's clock ticking in the subtitle (sent once as `serverTime`, advanced in the browser), the hub's own machine shown by the address its last check found instead of `host.containers.internal`, bookmark groups or separators, nameless icon-only bookmarks, panel-page suggestions in the bookmark dialog. Open:
   - The top bar from the design still lacks the **notifications bell**. The account menu and the Dark/Light/System theme menu exist.
   - The customize draft lives in one browser only.
   - Search auto-routing to the web can leak internal hostnames or tokens to a search engine. The owner hasn't decided whether to make web search explicit only.
3. **Design audit leftovers** (audit 2 scored 7/10; full report and screenshots are in the project files, not the repo). Still open after PR 60: N6, N7 (project card name crushed on phone), N10, N13, N14, M12, and the "Low" list.
4. **Known functional gaps,** from the build notes:
   - Deploys: `healthcheck` and `depends_on` conditions work (`hub_ops::health`; a deploy waits for every checked service to be healthy), but a failed check has no rollback: the replaced containers are gone and the unhealthy one keeps running (the error lists what is left). Podman checks need the user's systemd session; preflight's `health` check warns when it's missing. (A Git push that arrives mid-deploy now waits and deploys after it: status `waiting`, one per service.)
   - Docker servers: the proxy, its DNS and the one-click S3 stay Podman-only on purpose, see the decisions above. `build:` works there by streaming each context to the daemon (`Containers::prepare_builds`), so a dockerfile outside its context is refused.
   - A deploy now removes the images it moved the service off (`remove_replaced_images` in `src/support/deploys.rs`): only those, with a plain `rmi`, so an image another container still runs is kept and logged. Nothing prunes anything else: images that piled up before this change, and leftovers of deploys that failed, stay until removed by hand.
   - Backups: `APP_PREVIOUS_KEYS` not in the hub bundle; adopted DBs restore only via the service volume; restoring to another server leaves old containers behind.
   - Databases: `_FILE` secret env vars aren't read by dumps; credentials passed as `--env` (visible in `podman inspect`).
   - Proxy: no PROXY protocol on raw TCP (backends see the proxy's IP); IPv4 targets only; firewalld and ip6tables not handled.
   - Local DNS: servers don't resolve `.internal` names themselves.
   - T3 Code: Claude/ChatGPT sign-in is still manual per server; the main instance needs a public or LAN domain to open from a device outside WireGuard; no uninstall button (remove the service).
   - Authentik: `ROOT_URL` must be reachable from the browser and from app servers (a public domain; `.internal` fails because of the hub CA). Removing Authentik leaves the apps' `SSO_*` vars.
   - Loki has no auth (WireGuard only) and no provisioned dashboard.
   - LAN hairpin: LAN-to-LAN traffic between two nodes at the same site goes through the gateway.
5. **Roadmap not started:** optional API-key gateway for AI; Hostinger/Namecheap (placeholders only, on purpose); Nextcloud-like features (last).

## Gotchas that cost time before

- Laravel for Rust binds route models by the snake_case **type** name, not the handler argument name (e.g. `{s3_destination}`).
- `laravel::now()` panics outside a request (WebSocket tasks, background threads). Use the std clock there.
- `<meta name="referrer" content="no-referrer">` breaks `Redirect::back()`. Keep `same-origin`.
- The hub returns 400 for any `Host` other than `APP_URL`'s.
- `podman --env-file` doesn't strip quotes: keep env values unquoted.
- MariaDB auto-commits DDL, so migrations must be idempotent (`support::public_ids::add` is the pattern).
- tokio `Command::output()` overrides a configured stdout; use `spawn` + `wait_with_output`.
- No `podman compose`: `hub-ops/compose.rs` parses a Compose subset into plain `podman run` steps. Containers are `{app_name}-{svc}` with label `rizzy.stack`.
- Reboot survival is `--restart always` + `podman-restart.service`, not Quadlet, for user services.
- Deploys run in-process (`laravel::task::background`), not on a queue worker. A `runner` token marks rows from a dead process as failed.
- Garage binds must be `0.0.0.0`, not `[::]`; it panics on hosts without IPv6.
- T3 Code refuses plain http except loopback/Tailscale, so instance links use https `.internal` names + the hub CA (`NODE_EXTRA_CA_CERTS`), and the proxy must send `X-Forwarded-Proto: https`.
- Every page mounts its own `AppLayout`, so chrome remounts on each Inertia visit. Entrance animations must be gated by module-level "already shown" state or they replay on every click.
- Never use `window.confirm`; use `confirm()` from `lib/confirm` or `components/ConfirmForm`.
- Icons are imported only in `components/ui/Icon.tsx` (Rune Icons via `runeicons-react`). Colours only through the semantic tokens in `resources/css/app.css`; accent as text or border = `accent-ink`. `src/support/colors.rs` and `resources/js/lib/colors.ts` are twins.
- Monaco can't parse `color-mix()` CSS values; its theme colours are resolved through a canvas.
- Favicons load in the browser only. If a server-side fetch is ever added, block private IPs and cap size and time (SSRF).
- Crun inside a Proxmox LXC once froze the host kernel. That's why containers are unsupported install targets.
