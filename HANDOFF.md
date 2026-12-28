# Handoff: state of Rizzy Hub (26 Dec 2026)

Read this first if you are an agent picking up the project cold. `AGENTS.md` has the coding rules, `DESIGN.md` the binding design standards, `README.md` explains features to users, and `PRODUCT.md` has the product and design brief. This file covers what those don't: what exists, the contracts to build on, the rules that must not be broken, what is open or was never proven, and the traps that aren't obvious from the code.

Checked against `main` at `d0ef970` (26 Dec 2026), the end of the "Dokploy-grade" build (24 to 26 Dec, on top of `124143e`) and of the polish rounds after it. Where something was only tested with fakes, it says so.

## What the project is

A self-hosted personal hub for one person, maybe a few accounts on a shared box. It combines three things:

1. **A browser startpage** (Home): widgets, search, bookmarks, read-only status. Available after a normal login; the hub's own numbers show there while locked too.
2. **A Dokploy-style control plane**: projects, Compose services, containers, remote servers, proxy, DNS, backups, databases, Git deploys, catalog apps, single sign-on, alerts. Available only after **unlocking**.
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
- **Reverse proxy:** Traefik only (OpenResty dropped). Reach is decided by the name, with no override: `.lan`/`.home` = LAN, `.internal` = inside WireGuard, anything else = internet. The hub picks the proxy (`routing::proxy_for`); nobody chooses one for a service. Only an outside route says from which machine it is reached.
- **`.internal` names** the hub gives out look like `<project>-<service>-<hash6>.internal` (hash at the end, his choice) and are stored once and never re-derived. A person may choose another one for a service beside it. None may ever be resolvable from the LAN.
- **Published ports bind to the machine's WireGuard address by default.** Explicit host addresses in Compose are kept.
- **Outside proxy routes** take one target field: `ip:port`, or a name that defaults to 443/80.
- **Names of a service** (owner, 2026-12-27): only under a domain of a connected DNS account, or ending in `.lan`, `.home` or `.internal`. `HostnameField` suggests them and names who holds a taken one; `proxies::check_new_name` decides. Outside routes may use any domain. The Cloudflare mark stands beside the name only where a Cloudflare zone holds it.
- **DNS:** Cloudflare only. Hostinger/Namecheap are disabled placeholders in the picker; don't build them.
- **Backups** need an S3 destination; without one the option is greyed out. A same-machine S3 is allowed, with a data-loss warning. Multiple destinations run by priority and each gets a copy. **A service opts in** (owner, 27 Dec): `services.backup_enabled`, off by default. Three levels: the constants in `src/config/backups.rs` (daily, 03:00, keep 3), the project, which copies them when it is made and says how new services start, and the service, which follows its project or has its own. `support/backup_plans.rs` is the only reader of a service's backup columns.
- **UUIDs, not numeric ids,** in every URL, form value and page prop. Use the ORM, not raw SQL.
- **One tab for all supported apps** (owner, 24 Dec, reversing a tab per app): `/apps` lists every catalog app with where it can run. T3 Code is managed on `/apps/t3code` (`/ai` redirects there), Authentik on `/sso`, which belongs to Apps and is titled Single sign-on. Installs land in an automatic "Apps" / "AI" project; Garage is no service and lands in none.
- **Every list is a `DataList`** (owner, 24 Dec): one shared generator with search, filters, filters per column, opt-in columns, paging, and a default grouping wherever a list holds more than one kind of thing. See `DESIGN.md` section 5.
- **Design is judged on every change:** he wants each page rated for looks, usability and motion, and each new thing rated for whether it fits this project at all.
- **Dropped, don't build or re-propose:** scheduled API token rotation; installing inside a container (Proxmox LXC) is unsupported.
- **Parked last:** Nextcloud-like features (files, task boards, mail). That is a second product.

## Decisions made during the build that await the owner's yes

The lead decided these so the build could go on. The owner has not confirmed them. Ask before building on top of one in a way that is hard to undo.

| Decision | What it means for him | What changing it costs |
|---|---|---|
| Panel sign-in is OpenID Connect only; **SAML and SCIM are not built** | Any OIDC provider with an RSA, EC or Ed25519 signing key works. Accounts are made by hand | SAML is a second protocol with its own signature checks (large); Authentik can stand in front of a SAML provider instead. SCIM needs an API that creates accounts, and every account can unlock everything |
| **An Authentik from before the build counts as incomplete.** "Finish setup" exists only while nobody but `akadmin` and service accounts is in it | What was connected keeps working, nothing new can be connected. If people already have accounts there, the only way is to start over | Loosening `authentik_setup::ready` and `pristine.py`. It gives up the guarantee that the hub knows who the admin is |
| **`akadmin` is deactivated once the setup is proven**, and the hub never adds or resets an admin | He signs in as the admin he typed. If that password is lost, the way back is a shell in the Authentik container; nobody has rehearsed it | Small in code (`retire_akadmin.py`), but it brings back a second superuser |
| **Grafana is one per hub** (so is Forgejo) | A second install is refused, naming the machine that has it | One word (`Topology`) in `src/support/catalog.rs`, plus deciding which Grafana gets the proxies' access logs: `proxy_logs::sink` picks one |
| **A foreign OIDC provider serves panel sign-in only** | Google or another Authentik can open the hub, but is never wired into Grafana, Forgejo or a guarded domain | Large: wiring needs the provider's admin side, which the hub only has for its own Authentik |
| **An SSO sign-in never unlocks** | After signing in he still types his password, a code or a passkey for anything that touches a server | Small in code, but the second tier would then be only as strong as the identity provider's session |
| **Own list engine, no TanStack** | Nothing visible. No column resizing or virtual rows | Replacing `resources/js/lib/list.ts` behind `DataList`; the pages would not change |
| **The catalog tab is called "Apps", at `/apps`** | "Service" already means one Compose file | A rename of the route, the sidebar entry and the copy |
| **The sidebar has seven entries and Settings**: Home, Projects, Apps, Containers, Servers, Network, Backups | AI, SSO and Git lost their entries. T3 Code and Single sign-on are under Apps, Git accounts under Settings, and the search (Ctrl+K) finds all three | One line each in `layouts/AppLayout.tsx`. If he misses T3 Code, the fit audit suggests a tile on Home rather than a second page |

Questions from the fit audit that only he can answer:

- **Hostinger and Namecheap** stand in the DNS account dialog as "not supported yet". He had them kept as placeholders. The audit rates them 0 of 5 for fit: a list with one working choice is no choice. Remove them, or keep them?
- **The project that catalog installs land in is called "Apps", like the tab.** The audit suggests "Installed apps". Existing hubs would need their project renamed too (`APPS_PROJECT` in `handlers/app_installs.rs`).
- **SAML and SCIM** (first row above) were part of the Dokploy sign-in features he asked for by name, so tell him plainly that they are missing.

Two things he should know, not decisions but consequences:

- **There are no roles, so any account can delete any other** (Settings > Accounts and sign-in), sign-in links and startpage included. Only the last account is protected.
- **"Turn password logins off"** exists (Settings > Accounts and sign-in) because Dokploy has it. It can shut out every account that isn't linked, and the way back is a command on the hub's machine.

## How the owner works

- Wants blunt, unsugarcoated critique. Push back on weak ideas.
- Standing permission: build from the backlog freely, "as a co-owner", and merge PRs yourself once CI is green. GitHub auto-merge is disabled on the repo, so merge through the API.
- Home/startpage follow-ups and the whole December build were pushed straight to `main` without PRs at his request. Other work went through PRs.
- After each push to `main`, the hub's test VM gets the new image (`ghcr.io/lyuksovannyy/rizzy-hub:latest`, built by `.github/workflows/image.yml`), then the user units `rizzy-hub.service` and `rizzy-hub-scheduler.service` restart. Never `podman system prune` there.
- He allows free use of his test domain and his two test nodes. On his VPS, don't touch the mail server. Ask before anything irreversible on his machines (deleting partitions, data).

## Layout in one screen

- `src/routes/web.rs` holds the guest and signed-in routes; the unlocked tier is one file per area in `src/routes/web/` (`ai, apps, backups, containers, git, network, projects, servers, settings, sso`). `tests/route_tiers.rs` lists **every route of every tier and method** and fails on one that is missing or in the wrong tier.
- Unlock flow: `src/http/middleware/unlock_gate.rs` refuses a locked request (GET page → `Locked` page at 403; Inertia form → 303 back with the `unlock.prompt` flash; JSON, WebSocket and other methods → plain 403). `POST /unlock` takes `to` (followed only if it is a local path, see `unlock::destination`) and `reload` (the locked page asks for a full load). The dialog is `components/UnlockDialog.tsx`, mounted by `AppLayout`; `lib/unlock.ts` opens it (`requestUnlock`, `unlockFirst` on locked links). Shared props `unlockMethods` (passkeys/TOTP, queried only while locked) and `unlockPrompt` feed it. Running out of unlock: `useUnlocked()` counts down to `unlockedUntil` on the server's clock (shared prop `now`), and `AppLayout` reloads the page's props 2 s after the deadline (never earlier: a request to an unlocked page would push it). Home also stops feeding withheld kinds into search and the subtitle right away, by the server's `reveals` rule. History: Lock now, gate refusals and the first request after an unlock runs out (`forget_expired_unlock`, web group) send `clearHistory`, so Back refetches instead of showing unlocked props. That only works where history is encrypted (https, localhost); over plain http on a LAN address the props sit unencrypted in the browser's history state, and Back can still show them until the next request.
- What counts as use: polls send `X-Hub-Poll: 1` and don't push the idle deadline (`usePoll`, `router.poll` and deferred props are marked in `lib/unlock.ts`). An automatic reload uses `reloadUnattended()`, never `router.reload()`; a hand-written `fetch` on a timer sends the header itself. A terminal or an open log ends when the hub locks (`Lease::ended` in `support/unlock.rs`).
- `src/support/`: the real logic.
  - Work: `deploys.rs`, `rollbacks.rs`, `operations.rs` (runner and heartbeat), `backups.rs`, `database_backups.rs`, `hub_backups.rs`, `databases.rs`, `git.rs`, `env_edits.rs`.
  - Network: `network.rs` (WireGuard), `proxies.rs`, `guards.rs`, `certificates.rs`, `dns.rs`, `proxy_logs.rs`.
  - Sign-in: `oidc.rs`, `authentik.rs`, `authentik_setup.rs`, `authentik_shell.rs`, `sso_wiring.rs`, `outposts.rs`, `account_sessions.rs`, `unlock.rs`, `passkeys.rs`.
  - Apps: `catalog.rs`, `forgejo.rs`, `agents.rs` and `harnesses.rs` (T3 Code).
  - Watching: `health_watch.rs`, `live_status.rs`, `notifications.rs`, `machines.rs`.
  - Lists: `lists.rs`, `removals.rs`.
- `src/events/` and `src/listeners/`: `OperationFinished` and the listener that turns it into a notification.
- `crates/hub-ops/`: Podman and Docker, SSH, Compose parsing, WireGuard, Traefik, Garage, terminal pty, `inventory.rs` (containers, images, volumes), `run_env.rs` (secrets on stdin), shell scripts. **Must never import `laravel`.** Build commands as argument vectors, never shell strings from user input.
- `resources/authentik/*.py`: the scripts the hub runs inside Authentik with `ak shell`, on stdin. `resources/catalog/*.yml`: Compose templates. Both are compiled in with `include_str!`, so the `Containerfile` must copy them.
- `src/console/mod.rs`: the scheduler, a unit of its own in production. Backups every 15 min, automatic updates and the cleanup looked at every 15 min and done once in their night, certificate renewal 04:30, T3 links hourly, stuck Authentik setups and unfinished wirings every 5 min, cut-off work and undelivered notifications every minute, health every 5 min. The **web server** has two ticks of its own in `src/app.rs`: `reopen-guards` and `waiting-deploys`, every minute.
- `resources/js/components/ui/`: shared parts; `ui/list/` is `DataList`, `ui/Status` the one status map. `components/<area>/`: parts of one area's pages. Every `.tsx` under `resources/js/pages/` is an Inertia page, so nothing else goes there.
- Page chrome (owner, 2026-12-22): every page sits in one column, `max-w-7xl` with the same gutters, set only in `AppLayout`; no page breaks out of it (not the terminal, logs or the DNS table either), and Home's widget grid spans it (cells take the column's width and a square cell's height). The top bar shows a breadcrumb (`components/Breadcrumb.tsx`): `AppLayout` derives the section (sidebar entry, its icon, and the tab inside Containers/Network/Backups/Settings) from the URL, and pages pass the rest as `crumbs` (last one without `href` = the current page; `title` stays the document title). More than three nested crumbs, a bar too narrow for the trail, or a phone fold the middle into a "…" menu; on a phone the section icon opens that menu. Page titles show their icon bare at 44px (`PAGE_ICON_SIZE`), its outline held at 1.75px by `.page-icon` in `app.css`, and there are no "back to …" links: the breadcrumb is the way up. The sidebar and top bar (`PanelShell` in `layouts/AppLayout.tsx`) are mounted once and stay across visits.
- `deploy/quadlet/` + `install.sh` + `Containerfile`: production install. `Containerfile.dev` + `scripts/`: dev.

## What exists now, by area

**Navigation.** Sidebar: Home, Projects, Apps, Containers, Servers, Network, Backups, and Settings. Tabs: Containers (Containers, Images, Volumes), Network (Hosts, Proxies, Public DNS at `/domains`, Local DNS), Backups (Backups, S3 storage), Settings (Your account, Accounts and sign-in, Git accounts at `/git`, Appearance), Notifications (the history, and Channels at `?tab=channels`). Old addresses redirect: `/ai`, `/settings/sign-in`, `/settings/notifications`. The search in the sidebar and Ctrl+K find services, projects, databases, servers, hosts, apps and pages by name (`GET /search`, unlocked tier; the browser matches).

**Lists.** Every list of records is a `DataList`. Histories (deployments, service backups, dumps, hub backups) are paged by the server; everything else is filtered in the browser.

**Projects and services** (`/projects`, `/services/{uuid}`, `/deployments`). Compose services with tabs, databases inside services, deploys from Git. `/deployments` is the history of all services, grouped by day; a service's own Deployments tab groups by action, with unfinished work first. A log is fetched when a row is opened. After the last step a deploy watches every new container without a health check of its own (`hub_ops::steady`): 5 s without a restart (`HUB_DEPLOY_WATCH_SECONDS`), 15 s after one, 60 s at most for all. One that doesn't stay up fails the deploy, with its last 10 lines in the log.

**Safe redeploy** (`hub_ops::rollout` plans, `support/rollouts.rs` runs it). A deploy makes the new containers beside the old ones as `next.<name>`, tries each out as `try.<name>` where it can (no writable volume, its neighbours unchanged; one that starts beside the old container is tried out at its turn in the switch when its neighbours change too), and only then switches. Whatever holds a port or data a new container needs is stopped and set to restart `no`, never removed, until every new one is proven. A failure or cancel removes the new ones and starts the old ones again; the service keeps the status it had. Watching that gets no answer counts as not proven. `undo` never starts an old container while a new one that can't be stopped holds the same port or data (the row waits then), and a new container that is gone at the commit ends the deploy as failed with the old one back. A container whose image and settings did not change is left alone, unless it crashes or is unhealthy (`Existing.up`, `unhealthy`). While an old and a new container both run, neighbours reach either: no engine adds a network alias to a container that is on the network already, and leaving and joining again cuts its open connections (tried on Podman 6.2). There is no setting. `Deployment.held` (encrypted) has what another process needs to finish or undo it, by its `phase`: `prepare`, `switch`, `commit`; `rollouts::undo` and `rollouts::settle` read only that row. `recover()` leaves such a row alone in every process; the web server's tick `cut-off-rollouts` (`support/rollout_recovery.rs`) takes it over every minute once its runner is dead or let go. While the machine is silent the row stays unfinished and the service busy, because the only container that runs may still be called `next.`; after an hour one notification says "a deploy waits for nas", and a deploy still in `prepare` ends. When the machine is gone for good, `rollout_recovery::abandon` ends the row without asking it: restoring on another machine, "Restore all" and "only remove it from the hub" call it, and nothing else on the service page works then. The tick also catches up on `deploys::follow_up` of a good deploy that was cut off in it: such a row still has a `runner`, a finished one has none. `Deployment.containers` has what a good deploy left running, which the next one compares with. Standalone databases (`support/databases.rs`) are still replaced the old way.

**Deploy snapshots, rollback, cancel** (`rollbacks.rs`). A service keeps its last ten deploys and what is newer than the tenth (`rollbacks::trim`, at the end of every operation), and besides those only the operation that last touched its containers, the newest deploy of each of the last good versions (`maintenance.kept_versions`, two unless changed), and what an unfinished rollback returns to. Every deploy keeps its Compose file, variables (encrypted), commit, server and the image ID of each container on its row. A rollback is a deploy that starts those images by ID and pulls nothing. Kept as they are now: the Authentik sign-in, addresses the hub assigns, Forgejo's admin password. Never rolled back: volumes and data, so a database migrated by the new version stays migrated. The images of those good versions stay on the machine. The older settings are saved when the rollback has worked; if somebody saved something else meanwhile, that stays saved and the log says so. "Only bring back the Compose file and variables" in the rollback dialog puts those two back into the service without deploying; a deployment that can't be returned to but has settings on record offers it as "Bring back its settings". A deploy can be cancelled at once while it waits, and between two steps once it runs, until the old containers go. A cancelled deploy whose running step then fails ends as cancelled, without an alert.

**Containers** (`/containers`, `/images`, `/volumes`). Every machine answers in a request of its own, 25 s at most. Logs are streamed, limited by a time span and to the last 2000 lines at the start; a shell opens in the browser. Images go one by one by exact ID, from a plan the owner ticks or by the nightly cleanup below; a volume goes one at a time by typing its name. **Files of a volume** (`/volumes/{server}/{volume}/files`, `…/terminal`) open whether or not a container runs: `hub_ops::volume_files` starts one helper container (`archive::HELPER_IMAGE`, label `rizzy.helper`) per request and runs a fixed script in it, `support/volume_helpers.rs` decides who may. The hub's own volumes stay closed; while the hub works on a service its volumes are read only; `Containers::remove_helpers` ends what is open before a deploy stops a container and before a backup, restore or removal. A machine that can't pull the image gets it from the hub (`Containers::hand_over`), by digest, so the hub's own tag never moves. **The hub never calls any engine's `prune`.** The hub's own containers can't be stopped or removed, and a service's containers are left alone while the hub works on it.

**Automatic updates** (`image_updates.rs`, label `rizzy.update: 'true'` or `patch`). Once a night the scheduler asks the registries about the image each such container *runs*, never about what the tag names on the machine, and deploys what is newer through the safe redeploy. It starts from the current deployment: an edit nobody deployed stays saved and out of it, Git is not fetched, and no neighbour is touched. `patch` changes one tag, in what is deployed and in the saved file. An image is noted as bad on `image_updates` before it first runs and cleared when it works, so one that took the hub down is not tried again either; a pull that failed marks nothing, and somebody can still press "Update now". Only reported: a container with an unnamed volume, one that keeps data on Podman before 5.1, a version the repository names, a service with a part that is down, and containers the hub didn't start. "Could not check" is `unknown`, never "Up to date". It waits for a backup due that night.

**Cleanup** (`cleanups.rs`, Settings > Maintenance). Once a night: images of versions beyond `kept_versions`; containers, helpers, repository copies and data folders that cut-off work left; untagged images if that is switched on. Everything by ID or exact name, never forced, busy and kept asked again before each, and nothing of that kind younger than a day, because deploys run in another process. A repository copy is told by its label `rizzy.source`: a Compose volume called `source` has the same name (`<app>-source`).

**Servers.** One page with CPU, memory and disk over the last day. While a server isn't ready it has the tabs Overview and Setup; later "Setup and restore" in the header's menu opens Setup, which also holds "Restore all" for a replaced machine. Removing a server is last in that menu.

**Network** (`/hosts`, `/proxies`, `/domains`, `/local-dns`). `/hosts` lists every hostname of every proxy, grouped by reach (outside routes, Internet, LAN, WireGuard folded away), or by domain, proxy or project. It shows the sign-in in front of a host and its certificate. A host can be edited in place (`PUT /service-domains/{service_domain}`, `proxies::change`): port, public port, SRV service and Cloudflare choice, and for an outside route its target and the machine it is reached from, but not its name or type. One that moves is served by the new proxy before its DNS follows and the old proxy lets go. A proxy whose server is gone for good can be forgotten (`DELETE /lost-proxies/{proxy}`): only once something about it failed, with no hosts left and the server not answering. If that server comes back, its Traefik still asks at an address the hub no longer reserves.

**Apps and placement rules** (`/apps`, `/apps/{app}`, `catalog.rs`). Forgejo and Grafana: one per hub. T3 Code and Garage: one per server. Authentik: one core per hub plus outposts. Garage is no service: `handlers/s3_installs.rs` installs it, the hub knows it by the S3 destination it added, and "Running" means the last test wrote a file. Uninstall finds it by its access key; files that are kept move to `~/.local/share/rizzy-hub/s3/<name>.removed-<time>` on the server. Removing only the destination leaves Garage running, and the hub can't uninstall it afterwards. The unique `app_installs.singleton_key` makes the database refuse the second of two simultaneous installs. Hand-written copies are recognised by image and listed as detected, but not prevented. A new Forgejo starts with registration closed and an admin the hub made (`ADMIN_USERNAME`, `ADMIN_PASSWORD` in its environment); older ones keep their registration setting and the page warns when it is open.

**Alerts** (`health_watch.rs`, `notifications.rs`, `/notifications` with its Channels tab). The scheduler looks at every machine every 5 min: unreachable, engine silent, disk 90% full, a container that should run and doesn't, a certificate within 14 days of its end. Told after two bad looks, over after two good ones; what comes back within an hour is told once more as "again" and then left alone until an hour of good looks. Failed and partial operations are told too. Channels: ntfy, Telegram, Discord, webhook, sent in order, retried for a day. Kept 90 days, 500 at most. The bell and the page need an unlocked session, because messages name servers.

**Live status.** `services.status` is only what the last deploy left. `LiveStatuses` corrects it from the last health look (down, missing, partial, unhealthy) on Home, projects, services, databases and server pages. `/apps` still shows the stored status.

**Panel sign-in** (`oidc.rs`, Settings > Accounts and sign-in). OIDC providers added at runtime. An account links itself while unlocked; a sign-in matches by provider and subject only, never by email, and never creates an account. Password logins can be turned off from a session a provider opened; `hub:sso-off` turns them on again. The same tab lists and deletes accounts; Your account lists sessions and changes the password.

**Authentik setup** (`authentik_setup.rs`, `/sso`). `installing → creating_admin → verifying → ready`; anything short of that is `incomplete`, and a ready one whose admin is no longer as proven is `suspended`. The hub makes the admin once, reads it back, deactivates `akadmin`, and leaves a completion mark inside Authentik so a hub restored from an older backup can't redo it.

**Automatic connections** (`sso_wiring.rs`; the code says wiring, the interface says connect). `/sso` is the only place to connect or reconnect an app. Once ready, the hub makes itself a client, links the account that ran the setup, then connects Grafana and Forgejo and puts a guard in front of T3 Code's public names; a T3 Code without one isn't listed. Apps and names added later follow within five minutes. Each new connection gets a group in Authentik with only the admin in it; people are added there. What somebody disconnected stays off until asked for. Setups finished before 26 Dec don't know who ran them, so they connect nothing by themselves: press "Connect everything". Connections from before groups stay open to everyone in Authentik until "Reconnect" is pressed on each. The hub signs in over https only, so Authentik needs a domain.

**Guards and outposts** (`guards.rs`, `outposts.rs`). Any HTTP host can ask for an Authentik sign-in. The proxy asks the outpost on its own server if there is one, else Authentik itself. An outpost is an ordinary service, one per server, that follows Authentik's version.

## Contracts to build on

- **`DataList`** (`components/ui/list/DataList.tsx`; props documented in `ui/list/types.ts`, example and checklist in the appendix of `DESIGN.md`). An `id` is unique and never renamed: it names the URL parameters and the stored preferences. Two lists with different columns need two ids (`deployments`, `service-deployments`).
- **Server lists** (`support/lists.rs`). Take `asked: ListQuery` as a handler argument, declare columns, answer with `Paged<T>`. What isn't declared is ignored; a filter value nobody knows matches nothing. Use `sortable_text` for names (SQLite puts capitals first) and filter by UUID where names can repeat. Examples: `handlers/deployments.rs`, `dump_backups.rs`, `service_backups.rs`.
- **Following work:** `lib/useFollow` for the page, `components/history/OperationLog` for a log, `GET /{deployments,backups,database-backups,hub-backups}/{uuid}/log`.
- **Operations** (`support/operations.rs`). Every long operation has a `runner` and a `heartbeat_at` (15 s beat, cut off after 2 min of silence). Start through the module: `deploys::start_if_free` plus `busy_message` for people, `start_or_wait` for pushes, `claim` or `start` in the three backup modules, `databases::start`. `None` or `false` means busy: say so. Before each step that changes something, ask `deploys::keep` or `operations::still_owned`. End only through the module's `finish()`, which dispatches `OperationFinished`. Never set a final status by hand, and never judge ownership by a heartbeat's row count (MariaDB doesn't count unchanged rows).
- **`ReadyAuthentik`** (`authentik_setup::ready`) is the only ticket for writing into Authentik. It can't be built elsewhere, so skipping the check doesn't compile. Imports confirm the admin again in their own transaction.
- **Guards:** a form asks for one with `authentik` (`guards::asked_for`, then `guards::choose`, or `Attachment.guard` for a new name, which is `Starting`: closed until its Authentik knows it). `guards::set_up` and `guards::serve` are the only ways to turn one on, `guards::act` the only way to start or stop a container by hand, `guards::standing` what a visitor meets. `proxies.guards` is written only by the push that holds the proxy's turn. It also has a keyed fingerprint of the middlewares each name has there (`ToldGuards.rules`): `middlewares::are_taken` compares it with what is wanted, for the lists, for saving again and for `guards::reopen`.
- **Wiring:** `sso_wiring::connections` is what every page shows; targets are `panel`, `app:<uuid>`, `guard:<uuid>`.
- **How people get in:** anything that changes it calls `SsoProvider::take_turn()` first in its transaction and reads what it depends on afterwards. Take a provider's network rights from `SsoProvider::access()`.
- **Alerts:** `notifications::send(Message)`. Operations need only `OperationFinished`.
- **Statuses:** `LiveStatuses` in Rust, `<LiveStatus>` and `ui/Status` in React. A new status goes into that map.
- **`app_installs`** is written by `app_installs::create_service` (T3 Code: `agents::install`). Ask `catalog::taken` and `catalog::unfit` before installing. An outpost's `parent_id` is the core's `app_installs.id`.
- **Editing a catalog `.yml`:** append its new fingerprint to `App.releases` and keep the old ones; a unit test prints it. A deploy replaces only a Compose file that matches a release. T3 Code and the outpost have none.
- **The local engine** is `Hub::containers()`, nothing else. Any machine: `support::machines::Machine`.
- **After deleting a row:** `removals::return_to`, so a filtered list comes back as it was.
- **Migrations** are additive and safe to run twice (MariaDB commits every DDL statement).

## Security rules that must not be broken

| Rule | Where it is enforced | Test |
|---|---|---|
| Anything that touches a server, an agent or another account is in the unlocked tier | `routes/web.rs`, `require_unlock` | `tests/route_tiers.rs` |
| Polling never keeps full access open; shells and logs end at lock | `unlock_gate.rs`, `support/unlock.rs` | `tests/unlock.rs`, `tests/containers.rs` |
| Nothing is imported into an Authentik that isn't proven right now | `authentik_setup.rs`, `resources/authentik/apply.py` | `tests/authentik_setup.rs`, `tests/sso_wiring.rs` |
| A guard fails closed. The proxy trusts only an address where the hub saw Authentik's or an outpost's own container; otherwise 503. Only a guard put on a name that was **open already** leaves it open, 3 min at most, until the outpost knows the host; one that was guarded, closed, limited by a middleware or made with its sign-in never opens. A middleware about who gets in (`middlewares::for_route`) that can't be read or built is a 503 too, and `middlewares` or `authentik` missing from an edit means unchanged | `guards.rs`, `middlewares.rs`, `hub_ops::outpost`, `hub_ops::proxy` | `tests/guards.rs`, `tests/outposts.rs`, `tests/middlewares.rs` |
| No other service, container or raw route gets that address while a proxy may still ask it | `guards::close_before`, `act`, `refused_routes` | `tests/guards.rs` |
| One push per proxy at a time, routes read inside it | `proxies.rs` | `tests/proxy_pushes.rs` |
| An Authentik that something depends on can't be removed | `authentik::dependents` | `tests/authentik.rs`, `tests/outposts.rs` |
| Sign-in by provider and subject only, asymmetric keys only, never unlocks | `oidc.rs`, `sso_logins.rs` | `tests/panel_sso.rs` |
| A provider's requests reach the LAN only if its issuer was there when it was saved | `oidc.rs`, `sso_providers.on_local_network` | `tests/panel_sso.rs`, `support::oidc::tests` |
| Password logins never go together with the last link | `sso_enforcements.rs`, `SsoProvider::take_turn` | `tests/panel_sso.rs` |
| Secrets never stand in a process's arguments: environments reach the engine on stdin, scripts and their secrets too | `hub_ops::run_env`, `exec_with_input` | `run_env.rs`, `compose_podman.rs` |
| A refused form leaves no secret in the sessions table | `SECRET_FIELDS` in `src/app.rs` | `tests/secret_input.rs` |
| Nobody can make up their address; an account takes 50 wrong passwords an hour from anywhere | `HUB_TRUSTED_PROXIES`, `install.sh`, `sessions.rs` | `tests/installer.rs`, `tests/account.rs` |
| The hub never deletes by force, never prunes, and never deletes a volume with data nobody named. Unasked it removes only images of its own old versions, what its own cut-off work left, the copy it pulled to hand to a server and, if switched on, untagged images | `hub_ops::inventory`, `hub_ops::archive`, `cleanups.rs`, `volumes.rs` | `tests/containers.rs`, `tests/cleanups.rs` |
| Nothing in a volume leads out of it, and the hub's own volumes don't open | `hub_ops::volume_files`, `volume_helpers.rs` | `tests/volume_files.rs`, `volume_files_podman.rs` |
| The WireGuard helper refuses config keys that run commands | `wireguard-helper.sh` | hub-ops tests |

## Running and checking

- Dev: `npm run dev` (runs `scripts/setup.sh` first: `npm ci`, `.env` from `.env.example` = SQLite, key, migrate; then the server, a queue worker, the scheduler and Vite). Use this, not `cargo run`, on a fresh clone. Without `.env` the DB defaults to Postgres and nothing works.
- Before every push: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `npm test`, `npm run check`, `npm run types:check`. CI runs the same plus `npm run build`.
- Test machine needs: rustc 1.99+ (`rustup update stable`), `openssh-client` (tests call `ssh-keygen`), and `wireguard-tools` for the server tests.
- Tests never reach this machine's Podman: `app::testing` names a program that doesn't exist. `with_fake_podman()` + `podman_calls()` for a test that needs answers, `with_real_podman()` only in ignored ones.
- Flaky on a loaded machine, re-run before assuming a regression: `tests/git.rs` `pushes_during_a_deploy_wait_and_deploy_once_it_ends` and `a_signed_push_to_the_branch_redeploys_from_the_new_commit`; and any test that fails while booting with "database is locked". "Disk quota exceeded" means a small `/tmp`: set `TMPDIR`.
- To look at the UI without real servers: run the hub, then insert rows into SQLite. Docker Hub rate-limits; `mirror.gcr.io/library/<image>` works for pulls.

**Real-engine suites** are `#[ignore]`d. They need rootless Podman and network access, and clean up after themselves.

| Command | Proves |
|---|---|
| `cargo test -p hub-ops -- --ignored` | Compose, health checks, builds, databases, volume archives, inventory, sampling, pinned and replaced images. Add `RIZZY_TEST_RUNTIME=docker` to run it against Docker |
| `RUST_MIN_STACK=8388608 cargo test --test authentik_podman -- --ignored --nocapture` | The whole setup against a real Authentik and Forgejo (minutes, about 2 GB). Run it before changing the Authentik version |
| `cargo test --test outposts_podman -- --ignored --nocapture` | A real outpost and Traefik in front of a guarded host (about 2.5 min, 2 GB). Set `RIZZY_TEST_ADDRESS` if 172.17.0.1 isn't an address of the machine |
| `cargo test --test forgejo_podman -- --ignored --nocapture` | Forgejo's admin and closed registration |
| `cargo test --test rollbacks -- --ignored` | A rollback to an image whose tag moved on |
| `RIZZY_E2E_S3="<endpoint> <access key> <secret key>" cargo test --test backups -- --ignored` | A backup, its restore, and its way through a download and an upload to another service, through a real S3 server with a bucket named `backups` |

## Verified on real machines, and not

**On the owner's test fleet** (a hub VM, a second VM and a VPS that is the WireGuard gateway):

- Before the build: the three-machine WireGuard network, `.internal` names through both proxies, Traefik with Let's Encrypt wildcard certificates, T3 Code on two machines, proxy logs arriving in Loki, scheduled backups to S3, a hand-signed push deploying.
- 24 Dec, the build's first wave (`94c59d4`): the update, the scheduler taking a backup by itself, finishing an old Authentik's setup, real browser sign-ins to Grafana, Forgejo and a guarded domain, signing in to the panel through Authentik, a stranger refused.
- 26 Dec, `1294b70`, the first live round after the build:
  - The update with 22 migrations on MariaDB; every page opened without an error; the public sites unchanged throughout.
  - Lists against the real data, placement refusals, containers of all three machines read over SSH, the hub's own containers refusing to stop.
  - Connecting everything at once for the hub, Grafana and Forgejo with a sign-in through each; somebody outside the groups refused at all three.
  - A guard and an outpost on the VPS: stopped, the site answered 500 for seconds, then 503, never the page. It recovered, and removal handed the host back.
  - One notification for a stopped container, one when it ran again, and one for the stopped outpost.
  - A rollback by image ID and a cancelled deploy, both on the hub's own machine.
- 26 Dec, `d0ef970`, the second live round:
  - The update, every page and the old addresses in a signed-in browser, the public sites unchanged.
  - The defects of the first round are gone: a crash-looping container failed its deploy after 62 s, and with automatic rollback on, the old version was back 6 s after the failure. A deploy cancelled during a pull that timed out ended as cancelled without an alert. A container stopped by hand reads Stopped. The Action filter names each action once.
  - An outpost added while nothing was guarded, and one removed twice under load: every one of 2648 requests got the redirect. The exact start of that defect, an updated hub that never saw its Authentik's address, could not be made again there; `tests/outposts.rs` covers it.

**Against real software on a development machine:** the suites in the table above, on Podman; most of the `hub-ops` ones on Docker too.

**No proof on a real machine as of this writing:**

- A redeploy, a rollback and a cancel on a **remote** server, Podman and Docker: the old containers go on until the new ones are proven.
- A hub killed in each phase of a deploy (while it makes the new containers, during the switch, while it removes the old ones), and a machine unplugged for more than an hour between the switch and the end. The hub must finish or undo the deploy by itself, tell once, and never remove the `next.` container that serves. `tests/rollout_recovery.rs` has these cases against a stand-in.
- Deleting images and volumes on a remote server, and anything on a live Docker server.
- An unreachable server or a full disk noticed for real, and any message to a real ntfy, Telegram or Discord.
- The refusal to import into an Authentik that isn't ready (that one was ready the whole time), and a fresh Authentik set up from `/sso` on the fleet.
- A successful app install from `/apps`, and uninstalling a real T3 Code or Garage.
- Editing a host on a live proxy, moving it to another one included.
- The race handling on MariaDB; its tests ran on SQLite.
- An OIDC provider on a LAN or WireGuard address. A whole run of today's `install.sh`.
- `build:` rootless over SSH, a webhook sent by a real GitHub, restoring the hub on a new machine.
- A screen reader or a real touch device.

## Open work and weak spots

Nothing is in progress. In rough priority:

1. **Prove the rest on real machines** (the list above).
2. **Known defects.** The six found on the real fleet on 26 Dec are fixed in the code (`ec7ac68`, `ae86bf6`, `5df2dc1` with `7faa931`, `7077d65`, `f33524f`, `6b072a9`), and the second round found them gone. What is left:
   - A long reason under a deployment's status loses its start: "it exited with code 2 and was started again 190 times." doesn't say which container. `shortCause` in `resources/js/lib/history.ts` keeps only the part after the last ": " that fits in 70 characters. The log has all of it. Found in the second round.
   - A container that falls over after the deploy's watch ended (5 s for one that never restarted) isn't noticed by its deploy, so the old version doesn't come back. The health watch tells of it later.
   - A Docker container with restart policy `no` or `on-failure` that was stopped by hand and exits non-zero still shows as failed: Docker doesn't say who stopped it.
   - Removing a service deletes its deployment history (`deployments.service_id` cascades). Keeping it needs a nullable key and the names on the row.
   - `service_sign_ins.rs` (Disconnect) unlinks an app before it claims the deploy; `sso_wiring.rs` does it the right way round.
   - A service made only of one-shot jobs gets one "is down" alert.
   - Changing a server's address keeps the old machine's samples in its chart.
3. **Interface.** One reviewer scored it at `d0ef970` against the state before the build (`124143e`), and a second one checked the last fixes at `344c1a6`: looks 6.0 to 8.4, usability 5.0 to 8.7, motion 5.5 to 8.8, with no high and no medium defect left and about a dozen low ones.
   The three medium defects of the `d0ef970` score are fixed: the panel search listed T3 Code twice (`24566fd`), two lists printed raw timestamps (`47d296d`), and history rows were named only by a relative time (`a02f1c1`; rows are now named by the exact time in the hub's time zone, with the commit or image tags and the trigger). Exact times follow the hub's zone everywhere (shared prop `hubTimezone`); date filters on client-side lists still use the reader's own days.
   Low: long problem texts wrap to three lines, and a long failure reason in a deployment list now keeps its start but loses the cause at its end; back from another site with `#main` in the address can show "Home"; `/apps/<app>?install=1` opened directly reopens the install dialog on reload; on a phone the image line of a deployment without a commit wraps badly, and at 1440 "Started by" stands twice in a row; three Hosts columns with few values have no filter although `DESIGN.md` asks for one; unnamed volumes can't be hidden; small default widgets on Home; long help texts. The reviews never saw a finished Authentik setup, running outposts, a live deploy or a real phone.
   Also open: Git accounts can't be edited. Closing an old Forgejo's registration is a manual edit. Most SSH errors are shown as `ssh` words them. From the fit audit: taking something out of the hub without touching its server has several names ("Forget", "Take out of the hub", "Only take it out of the hub"), and installing on one server still has a review step that mostly repeats the form.
4. **Limits to know:**
   - Deploys: a Git service gets the branch head again on its next push. Deployments from before 26 Dec have no snapshot. A hub that stops before a deploy made its first container fails that deploy; later it finishes or undoes it, within about a minute of being back. A step under way is never cut off. A service with a fixed port or a writable volume is away between the stop of its old container and the start of the new one; the log says for how long. Podman before 5.1 can't change a restart policy, so there a reboot in the switch can start both. A trial that ends with code 0 counts as passed. The look at whether containers stay up makes every deploy with a container that has no health check about 5 s longer. Ownership is checked just before a step, so one already begun still finishes.
   - Docker servers: the proxy, its DNS and the one-click S3 stay Podman-only on purpose, so an outpost on a Docker server guards nothing. `build:` works there, but a dockerfile outside its context is refused.
   - Images: a deploy removes what it replaced except the last good versions, as many as Settings > Maintenance says; the nightly cleanup does the same for what a deploy could not remove. Images of removed services wait for the cleanup dialog on `/images`.
   - Backups: a service's backup covers what its last good deploy ran, also after a Stop, not an edit nobody deployed; a volume the machine doesn't have fails it; `deployments.git_source` notes the repository of a deploy; `backups.identity` and `manifest.json` beside the files say what it belongs to, and backups from before 27 Dec have neither. Its good backups are those with a copy left. A restore compares the two first (`support/backup_compare.rs`); what differs has to be agreed to, by the form's `accepts`; an upload that differs waits for the same after its first part. Both a restore and a backup stop every container until none starts again (`hub_ops::Standstill`), and a restore goes on to the next storage when a copy is damaged. Backups can be downloaded as one tar, unencrypted and without the service's variables, and uploaded to any service in parts of 8 MB, kept in `HUB_DATA_DIR/uploads` meanwhile (`backup_uploads.rs`), then in `HUB_DATA_DIR/backups/upload-<uuid>` until a storage has it: one that none took stays for a day, for "Try again" on its row. An uploaded one (trigger `upload`) is never due, pruned or taken by "Restore all". 5 GB went out and back in through a Traefik in front of a hub, with full access locked in the middle; moving to a second hub is not proven. `rizzy-hub hub:backup-plans` lists every service's settings and counts, also on a database that isn't migrated yet. `APP_PREVIOUS_KEYS` not in the hub bundle; databases adopted from a Compose file restore only via the service volume; restoring to another server leaves old containers behind.
   - Secrets: `podman inspect` shows a container's environment to whoever may use that engine; mongodump gets its password as an argument inside the container.
   - Guards: stopping or removing an outpost waits up to 4 s, until Traefik has read its new routes. A host answers 500 when its outpost dies until the hub has looked (at most a minute), then 503. While Authentik's machine is away the hub logs a warning every minute. "Forget" on a proxy takes any SSH failure for a dead server.
   - Sign-in: the hub trusts only public certificates, except for its own Authentik. An issuer that resolves to 127.0.0.1 through `/etc/hosts` is refused, and so is a hub that reaches the internet only through an HTTP proxy. Move a provider onto a LAN: save it again. Removing somebody at the provider doesn't end their open hub session.
   - Somebody who keeps guessing can hold an account's password login at its limit; open sessions and SSO still work.
   - Proxy: no PROXY protocol on raw TCP (backends see the proxy's IP); IPv4 targets only; firewalld and ip6tables not handled. Servers don't resolve local names by themselves; one that asks a DNS server of the hub on its WireGuard address gets `.lan`, `.home` and `.internal` names with an address it reaches. Traffic between two nodes at one site goes through the gateway when it uses WireGuard addresses.
   - Local names: a DNS server answers by the address it was asked on (`proxies::answers_for`): the serving proxy's WireGuard address, or on a home network its LAN address in the same /24, else the server's own, whose proxy passes the name on unopened (`Proxy.relays`). Web names travel with a PROXY header that the serving proxy believes only from those proxies: without it a device there could reach `.internal` names through the Host header. Raw ports carry no such header, so their backends see the passing proxy. Two homes that use the same /24 are taken for one. Proven with `crates/hub-ops/tests/local_names_podman.rs` on two networks, not on the fleet.
   - T3 Code: Claude/ChatGPT sign-in is manual per server; the main instance needs a public or LAN domain to open from a device outside WireGuard.
   - Loki has no auth (WireGuard only) and no provisioned dashboard.
5. **Home:** the customize draft lives in one browser only. Search falls through to the web as its last option, which can send an internal name to a search engine; the owner decided on 19 Dec to keep it that way. Positions are 0–1 fractions with twin logic in `components/home/grid.ts` and `src/models/home_widget.rs`: keep both in sync.
6. **Next features the build's plan put first:** credentials for private registries, CPU and memory limits in Compose, moving a service to another server.
7. **Roadmap not started:** optional API-key gateway for AI; Hostinger/Namecheap (placeholders only, on purpose); Nextcloud-like features (last).

## Gotchas that cost time before

- Laravel for Rust binds route models by the snake_case **type** name, not the handler argument name (e.g. `{s3_destination}`).
- `laravel::now()` panics outside a request (WebSocket tasks, background threads). Use the std clock there.
- `<meta name="referrer" content="no-referrer">` breaks `Redirect::back()`. Keep `same-origin`.
- The hub returns 400 for any `Host` other than `APP_URL`'s.
- `podman --env-file` doesn't strip quotes: keep env values unquoted. Values of several lines can't go through it at all; `run_env.rs` handles those.
- MariaDB auto-commits DDL, so migrations must be idempotent (`support::public_ids::add` is the pattern).
- tokio `Command::output()` overrides a configured stdout; use `spawn` + `wait_with_output`. It also inherits stdin, which made `ssh` hang: `Containers::command` sets an empty one.
- No `podman compose`: `hub-ops/compose.rs` parses a Compose subset into plain `podman run` steps. Containers are `{app_name}-{svc}` with label `rizzy.stack`.
- Reboot survival is `--restart always` + `podman-restart.service`, not Quadlet, for user services.
- Deploys run in-process (`laravel::task::background`); production has no queue worker. The scheduler is another process and leaves background work only seconds, so it awaits what it starts.
- An in-process lock doesn't cover the scheduler. Write the row, then look again; the older one stays.
- A SQLite transaction that reads first fails at once with "database is locked" if another one wrote meanwhile. Write first (`catalog::take_turn`, `SsoProvider::take_turn`).
- The framework saves the whole session as the request read it, so a slow poll can write older values back.
- Garage binds must be `0.0.0.0`, not `[::]`; it panics on hosts without IPv6.
- T3 Code refuses plain http except loopback/Tailscale, so instance links use https `.internal` names + the hub CA (`NODE_EXTRA_CA_CERTS`), and the proxy must send `X-Forwarded-Proto: https`.
- A polling reload replaces the page's props every time, the flash included. Don't cancel a running visit with another: row actions use `async: true` and a set of pending ids.
- Never put `CodeEditor` inside a `<label>`: in Chrome the click focuses the wrong field and typing goes nowhere.
- Authentik signs with HS256 until a signing key is picked, which the hub refuses. It makes `akadmin` again from the bootstrap password if it is deleted, so deactivate it.
- On a slow machine Authentik's first start can outlast the hub's wait, and the setup ends as incomplete. "Finish setup" goes on from there.
- Never use `window.confirm`; use `confirm()` from `lib/confirm` or `components/ConfirmForm`.
- Icons are imported only in `components/ui/Icon.tsx` (Rune Icons via `runeicons-react`). Colours only through the semantic tokens in `resources/css/app.css`; accent as text or border = `accent-ink`. `src/support/colors.rs` and `resources/js/lib/colors.ts` are twins.
- Monaco can't parse `color-mix()` CSS values; its theme colours are resolved through a canvas.
- Favicons load in the browser only. If a server-side fetch is ever added, block private IPs and cap size and time (SSRF).
- Crun inside a Proxmox LXC once froze the host kernel. That's why containers are unsupported install targets.
