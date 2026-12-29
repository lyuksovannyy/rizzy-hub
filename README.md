# Rizzy Hub

A self-hosted personal hub: a browser startpage, your AI agents, and a Dokploy-style control plane for your own servers, behind one login and a second "unlock" step. Podman first.

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/lyuksovannyy/rizzy-hub/main/install.sh | sh
```

No curl yet (minimal Debian images)? `wget -qO- https://raw.githubusercontent.com/lyuksovannyy/rizzy-hub/main/install.sh | sh` works too, and as root the installer adds curl itself.

On a Linux server or VM with systemd and at least 2 GB of memory. Installing inside a container (Proxmox LXC and the like) isn't supported yet. As root it installs Podman if needed and creates a `rizzy` user to run the hub; as a normal user it installs for that user. It pulls the prebuilt image, writes `~/.config/rizzy-hub/hub.env` with a random `APP_KEY` and a MariaDB container with a random password, starts the hub, the database and the scheduler as systemd services, and prints the URL and the one-time setup code. Run it again to update; it never replaces existing settings or the key. Details in [Run it in production](#run-it-in-production-podman--quadlet).

> Prototype. Built on [Laravel for Rust](https://laravel.com/rust) `0.3.0`, which is a public beta. The version is pinned exactly in `Cargo.toml` on purpose.

## What it does

| Tier | How you get there | What you get |
| --- | --- | --- |
| Startpage | Log in once, with your password or a sign-in provider you linked (the session lasts 30 days) | Search box, bookmarks, services found from container labels, this machine's load, memory and disk, remote server status, the hub's projects, service status and recent deploys (read-only), embedded Grafana panels |
| Full access | Unlock with your password, an authenticator code, or a passkey | Projects with Compose deploys and rollback, containers, images and volumes of every machine, servers, proxies and domains, apps to install (your T3 Code AI workspace and single sign-on among them), backups, alerts, settings and accounts |

Full access locks again after **1 hour without activity**, after **12 hours** at most, when you click **Lock now**, or when the browser drops the session-only unlock cookie. Browsers that restore sessions keep that cookie, so the idle timer is the real guarantee. The badge in the top bar shows when you're unlocked and how long is left. A page that refreshes itself doesn't count as activity, and an open terminal or log ends when the hub locks. Signing in through a provider never unlocks.

There is no separate unlock page. Click anything locked (a menu item with a lock, the **Locked** badge, a startpage widget's **Unlock** link) and the unlock dialog opens over the page you're on; after unlocking you land where you were going. Open a locked address directly (a bookmark, a reload, a new tab) and the page keeps its address, shows placeholders behind the same dialog, and loads for real once you unlock. Cancel it and you're back on the startpage.

The startpage shows its read-only widgets while locked too, with the hub's real numbers. Any widget that can show something private (notes, status, deploys, servers, bookmarks, panels and the rest, all but search and the clock) can be set to **Hide while locked** from its menu in customize mode; a servers widget can instead hide only its addresses, while locked or always. A hidden widget keeps its frame and title and shows a lock with an **Unlock** link, and the hub leaves its data out of the page entirely while locked. Customizing the startpage needs full access.

### Finding things

While unlocked, **Ctrl+K** (⌘K on a Mac) or the search at the top of the sidebar finds services, projects, databases, servers, hosts, apps and pages by a part of their name, projects and services also by their summary, from any page. The startpage's search finds them too.

### Lists

Every list works the same way: search, filters (also one per column, from its heading), sorting, groups you can fold, paging, and columns you can turn on when you want them. A list that holds several kinds of things starts grouped by kind: hosts by who can reach them, containers by the service they belong to, notifications by day. Short lists leave out the tools they don't need: the search and filter bar and the column menu come with 11 rows, and the headings of a shorter table still filter. A right click on a row or card opens the same actions as its `⋯` menu; Shift with it keeps the browser's own menu. Projects and services start as a grid, and **View** changes that. Hover a date for its other form: "2 hours ago" shows the exact time, an exact time how long ago it was. The search and filters are in the address, so a filtered list can be bookmarked; your columns and page size stay in the browser.

### Services on the startpage

Any container on the hub's machine with a `rizzy.url` label shows up as a tile on the startpage.

```sh
podman run -d --label rizzy.url=http://grafana.lan:3000 --label rizzy.name=Grafana --label rizzy.group=Monitoring docker.io/grafana/grafana
```

### Labels

A Compose file (or `podman run`) can carry these. Write the values in quotes.

| Label | Values | What it does |
| --- | --- | --- |
| `rizzy.name` | Text, 60 characters at most | Shown in place of the container's raw name, which stays under it |
| `rizzy.icon` | An icon of the hub (`star`), a logo (`brand:redis`), a link to an image, and for the hub's services a file: `repo:assets/icon.png` in the repository or `container:/data/icon.png` in the container | Shown beside the name |
| `rizzy.update` | `"true"`, `"patch"` or `"false"` | [Automatic updates](#projects-and-deploys). Anything else counts as off |
| `rizzy.url`, `rizzy.group` | An address, a heading | A tile on the startpage |

```yaml
services:
  web:
    image: docker.io/library/nginx:1.27.3
    labels:
      rizzy.name: "Shop"
      rizzy.icon: "cart"
      rizzy.update: "patch"
```

For a service of the hub the name and icon come from the saved file, so a change shows without a deploy. An icon file is a PNG, JPEG, GIF, WebP or ICO of at most 256 KB (no SVG), read after a deploy and after a save that changed it. The **Compose** tab sets the first three in a form. Homepage's `homepage.name`, `homepage.icon`, `homepage.href` and `homepage.group` count where the hub's own are missing. `rizzy.stack`, `rizzy.service`, `rizzy.database` and `rizzy.helper` belong to the hub and are ignored in a Compose file.

### Remote servers

There is one connection method: SSH, as a non-root user that runs rootless Podman (or Docker, see below). Each server's address is stored once, on the server record, and everything else refers to the server. When a machine moves or is replaced, you change it in one place.

1. **Servers → Add**. The hub creates an ed25519 key just for that server.
2. Run the one-line command it shows on the server, to add the key to `authorized_keys`.
3. **Check server** runs a read-only preflight over SSH (`crates/hub-ops/scripts/preflight.sh`). It checks the OS, the user, Podman, whether containers find each other by name, subuid/subgid, linger, the Podman socket, restart on boot and the Quadlet folder. Where containers don't find each other, it names the package to install, and apps of several containers (Forgejo, Grafana, Authentik) can't be installed there until a new check passes.
4. **Set up** runs `crates/hub-ops/scripts/setup.sh`. It's idempotent and unprivileged: it enables linger, `podman.socket`, `podman-restart.service` and the Quadlet folder for that user. It never installs packages, uses sudo, or touches sshd or firewalls. Anything that needs root comes back as the exact command for you to run.
5. **Connect WireGuard.** Every server joins the hub's own WireGuard network and keeps its address there for life; apps, proxies and domains use that address, never the machine's real one. One server with an open UDP port is the gateway, the others dial it. The one-time root command it shows installs a small helper, the only thing the hub ever runs as root.

A server's page shows its CPU, memory and disk over the last day, what runs on it, and a terminal. Once a server is ready, its setup is under **Setup and restore** in the `⋯` menu, and **Remove server** is last there.

The host key is pinned on first connect (`StrictHostKeyChecking=accept-new`), and a changed key is refused.

**Docker servers.** A remote server can run Docker instead of Podman; pick it under *Container runtime* when you add the server. This is the way onto machines where rootless Podman is awkward, such as a Proxmox LXC guest. The hub runs `docker` as the SSH user and still never uses sudo, so that user has to reach the daemon: put it in the `docker` group (which amounts to root on that machine) or run rootless Docker. Docker 25 or newer is needed; Debian 13 ships 26. The check lists what is missing with the command to fix it.

Deploys, managed databases, backups and restores, logs and the container list work as on Podman. Docker is for your own projects and containers. The hub's own parts (the reverse proxy and its DNS, Garage) run on Podman only, so put those on a Podman server; services on a Docker server get their domains through that proxy. `build` works there too; the Dockerfile has to be inside its build context. Docker publishes ports past `ufw`; the hub binds them to the server's WireGuard address, so they are reachable over WireGuard only. The runtime of a server can be changed while nothing is deployed on it, and the hub's own machine always runs Podman.

### Projects and deploys

A **project** groups **services**. A service is one Compose file, deployed on one machine: this one, or a remote server you added. A new one asks for a name, a machine and a short summary; the rest is on its page. Projects, services and servers can have an icon and a colour of your own, and projects tags. Deploy, redeploy, stop and remove each run in the background and write a step-by-step log you can watch on the service page. Container logs are one click away.

There is no `podman compose`: the hub reads the Compose file itself and starts one container per Compose service, on a network named after the service, where each container is reachable by its Compose name. Names are prefixed with the service's `app_name` (`blog-x1y2z3-web`), so two projects can both have a `web`.

**Where the file comes from.** The Compose tab begins with a switch. **Compose file** is written by hand. **Git repository** takes one of a connected GitHub or Forgejo account, or, with **No account (public link)**, any public `https://` or `http://` Git address, also one in your own network. Pick the branch and one of the repository's Compose files. You can put your own version in place of any file of the repository, up to 50 files of 200 KB: the hub keeps it, uses it at every deploy and says when the repository's file has changed since. Files other than the Compose file only matter to a service that builds its image, because relative bind mounts are refused. A push webhook deploys by itself. An address with a login in it is refused: add an account instead. Another repository gets a new webhook secret, so set its webhook up there.

**Editing.** The tab shows the services of the file as cards, with name, icon, version, automatic updates, volumes and each one's own piece of the text in a form, and below them the whole file. Both change the same text, and comments stay. A service without a health check says so on its card, and **Edit** has an example to copy. The environment is closed until you open it. What you type is kept as a draft in this browser, readable only while the hub is unlocked, until you save or discard it, for two weeks at most. **Redeploy** asks first when there is a draft, because a deploy runs what is saved.

Supported Compose keys: `image`, `command`, `entrypoint`, `environment`, `ports`, `volumes` (short and long form), `restart` (default `unless-stopped`), `depends_on` (list form: start order; long form: `condition: service_started`, `service_healthy` or `service_completed_successfully`, waited for before the dependent starts), `healthcheck` (`test` as a string, `CMD`, `CMD-SHELL` or `NONE`; `interval`, `timeout`, `retries`, `start_period`, `start_interval` (Docker servers only; Podman ignores it), `disable`; durations up to a day), `labels`, `working_dir`, `user`. `${VAR}`, `${VAR:-default}` and `${VAR:?error}` are filled from the service's environment box, which is stored encrypted. Other keys (`init` or `stop_signal`, for example) are ignored with a warning; relative bind mounts (`./data`) are refused.

A single port means both sides: `"8080"` is `8080:8080`, and Save writes it out. So `"80"` is port 80 of the machine. While you type, the hub says under the text when a port is taken by another service (also a stopped one, which keeps its port), by the hub itself, or needs root on that machine. A deploy that wants such a port is refused before anything stops, with the line to write instead; saving the file is not.

`build` (a context path, or `context`, `dockerfile`, `args` and `target`) works for services that deploy from a Git repository. On every deploy the hub downloads the repository at the fetched commit, puts your own versions of its files in place, copies it into a temporary Podman volume on the target server, runs `podman build --pull=newer` there and removes the copy (on Docker the files are streamed to `docker build`). Paths are relative to the Compose file and can't leave the repository. Without `image`, the result is tagged `localhost/<app>-<service>:latest`. A file written by hand can't use `build`.

Volumes are listed per service: named volumes are the service's data (what backups cover, once they are on), host paths are never backed up. A volume without a name (`- /data`) is deleted with its container whenever a deploy replaces that, and the file's warnings say so. Removing a service keeps its named volumes, and its backups in the storage, unless you tick the boxes.

**Reboots.** Podman has no daemon, so after a reboot `podman-restart.service` (enabled by Set up, with linger) starts every container whose policy is `always`. That's why `restart: unless-stopped`, the default, runs as `--restart always`; Stop sets the policy to `no` so a stopped service stays stopped (Podman 5.1+; on older Podman it comes back after a reboot). `on-failure` and `no` don't come back after a reboot. For services on this machine, enable it yourself: `systemctl --user enable podman-restart.service`.

**Safe redeploy.** The hub pulls, builds and creates the new containers first, while the old ones go on running. Then it swaps them. A new container that shares no fixed port and no writable volume with an old one starts beside it; the old one goes only once the new one is proven. Otherwise the old one stops first, so there is a short interruption, and the log says how long. It is stopped, not removed. If anything fails, or you cancel, or the hub can't see how the new containers are, the new ones go and the old ones run again; the hub checks that those stay up too, and says so if they don't. If an old and a new container share data and the new one can't be stopped, the old one waits, so the two never run at once. (Only a reboot in the middle of a deploy can start both, on Podman before 5.1; the log warns.) A container whose image and settings did not change is left alone, unless it crashes or is unhealthy; Redeploy makes that one anew. If the new version already changed the data in a volume, only a backup brings that back. There is no setting for any of this.

A deploy cut off by a hub restart is finished or undone within a few minutes; one that had made no container yet is marked failed, and you are told. If its machine is silent, it waits for the machine; one that had stopped nothing usually gives up after an hour. A push that arrives while something else runs on the service waits and deploys after it. While a backup runs, Deploy, Stop, Remove and restores are refused, because the backup is copying the volumes.

**Health checks.** They decide when a new version is good. With one, from the Compose file or from the image, the hub waits until it is healthy: for the check's start period and every retry, 10 minutes at most for each container. If it turns unhealthy, keeps crashing or time runs out, the old version comes back and the log shows the check's last output. **Without a health check the hub can only tell that a container started.** It has to run for 5 seconds from its first start (`HUB_DEPLOY_WATCH_SECONDS`); if it exits before that, the old version comes back. An app that has to start more than once needs a health check. The hub is patient where it is the reason itself: when a neighbour changes in the same deploy, or on a first deploy, a container may exit until its database answers, and then has to run for 15 seconds within about a minute. The hub looks before the next old container has to stop, and once more at the end. A container that publishes no port and has `restart: "no"` or `on-failure` may also end with code 0. What breaks later doesn't fail the deploy; an alert tells you. If an image's own check can't pass in your setup, every deploy of that file fails: write your own, or switch it off with `healthcheck: {disable: true}`. Podman ignores the check of an image in the OCI format, as most images are today, so write one in the Compose file there. A `CMD` test runs through the image's `/bin/sh` on both engines (Docker's CLI only takes a shell line, and Podman 5.4 mishandles the list form), so it needs an image with a shell. Rootless Podman runs checks from the user's systemd session; Check server warns when that is missing (`health`), and without it every deploy with a check times out.

**Automatic updates.** A container with the label `rizzy.update: 'true'` gets a newer image under its tag every night, one with `patch` also newer patch versions (`1.27.3` to `1.27.4`). Choose it per service on its card on the **Compose** tab. If the new image doesn't work, the old container goes on and that image isn't tried again. Changes you saved without deploying stay out of it. The hub waits for a backup due that night, and for a good one when the last failed; it doesn't install what you rolled back from, and it leaves a container alone that keeps data in a volume without a name. Registries that want a login can't be asked. **Settings > Maintenance** has the hour, a list of every such container and **Update now**. Containers you started yourself are only reported.

**Rollback.** Every deploy keeps what it ran: the Compose file, the variables, the commit and the exact images. **Roll back to this** on the Deployments tab starts those images again and puts the Compose file and variables back. Before you confirm, it says what comes back and what doesn't. **Volumes and data are never rolled back**: if the new version changed the database, the old version gets the changed one. The hub keeps the images of the last two good versions of each service on its machine (**Settings > Maintenance** changes how many), so older deployments, and ones from before this feature, can't be returned to. A service that deploys from Git gets the branch head again on the next push or Redeploy.

**Only bring back the Compose file and variables**, a choice in the same dialog, changes the service without deploying (for a Git service, only the variables count, because the next deploy fetches the file). A deployment you can't roll back to, such as a failed one, offers the same as **Bring back its settings**.

**Cancel.** A waiting deploy is cancelled at once, a running one before its next step. A command that has begun is never cut off, but waiting for a health check, or watching whether containers stay up, ends within seconds. Once the last step runs, the deploy ends as usual.

**Deployments** (from the Projects page) lists the deployments of every service, grouped by day. A service keeps its last ten, and the version that runs when that is older.

Known gaps: a `healthcheck` without a `test` (tuning only the image's own check) is ignored with a warning. Image builds work only for Git services (see `build` above).

A service page has tabs: **Overview** (the last deployment, containers, databases and volumes), **Compose**, **Deployments**, **Domains** and **Backups**. A container's card opens its log, a volume's card its files. Edit details and Remove sit in the `⋯` menu. **Healthy** means that a container runs and its health check, if it has one, passes.

**Databases belong to services.** A database image in the Compose file (official `postgres`, `mariadb`, `mysql`, `mongo`, `redis` and `valkey`, plus PostGIS/pgvector) is managed as soon as the file is saved or fetched, so the service's backups dump it; Redis and Valkey are copied with their volume. Stopping that on its page is remembered, and **Manage it** on the Overview turns it back on. **Add database** on the Compose tab offers PostgreSQL, MariaDB, MongoDB, Redis and Valkey, with the newest release chosen and written out in full (lines of MariaDB with long support are marked; without an answer from the registry a built-in version is used, and the page says so). It writes the block into the editor: a pinned image, its volume, a health check, a name and a logo, the password in the environment (never replacing a value already there, so an existing volume keeps its password), and `DATABASE_URL`, `REDIS_URL` or `VALKEY_URL` in the service you connect it to. Nothing is stored until **Save**. MySQL can't be added any more; what runs it keeps working. Creating standalone project databases is retired; ones made earlier keep running, keep their backups and are still listed on the project page.

### Containers, images and volumes

**Containers** lists every container on every machine, grouped by the service, database or Compose project it belongs to. A machine that doesn't answer shows its error and doesn't hold up the others. Start, stop, restart and remove, follow the log live (it starts with the last 2000 lines at most, and you can limit it to a time span), or open a shell in the browser. The hub's own containers can't be stopped or removed there, and a service's containers are left alone while the hub deploys or backs it up.

**Images** shows what takes up the disk. **Clean up** lists the images no container uses, you tick what goes, and each one is deleted by itself. Images a rollback needs are kept. Every night the hub also removes images of older versions and what cut-off work left behind; **Settings > Maintenance** says when and what. **Volumes** open like folders, whether or not their containers run: browse, edit text files up to 1 MB, upload (500 MB at a time), download (a folder comes as a `.tar`), rename, delete, or open a terminal. The hub does it in a short-lived container on the volume, so the first time a machine fetches a small Debian image. Files can only be read while the hub deploys or backs up the service, and an open terminal is closed then. A volume is deleted by typing its name, one at a time. The hub never runs `prune`.

### Network

- **Hosts**: every name your proxies answer, in one list. It starts grouped by who can reach it (outside routes, the internet, your local network, inside WireGuard), and can be grouped by domain, proxy or project. Each host shows its certificate and what decides who gets in: a sign-in, a password or a list of addresses. **Edit** in its menu changes its port or target, its Cloudflare choice, sign-in and middlewares while it keeps answering; for another name, add another host. A name can't lead to a port that belongs to another service on the same machine, unless you stopped that one. An outside route also says from which machine its target is reached.
- **Middlewares**: what a request goes through before it reaches an app. Two come with the hub (security headers and compression). Add your own once and tick them on any number of hosts: an IP allow list, a password, a rate limit, a redirect, taking a path off, and headers. If a proxy doesn't take a change, the host says "waits for the proxy" and the hub sends it again every minute. A host whose password or allow list the hub can't read answers 503 instead of opening.
- **Proxies**: one Traefik per server that needs one. You never choose one for a service: the hub picks it by the name and the machine. Removing one moves its services' names to another proxy first, which takes about a minute. If a server is gone for good, **Forget** takes its proxy out of the hub; do that only when that machine will never come back.
- **Public DNS**: the zones and records of your Cloudflare accounts, and all certificates.
- **Local DNS**: the servers that answer `.lan`, `.home` and `.internal` names. Any of them leads to every `.lan` and `.home` name, also one of a service on another machine, with an address the asker can reach. `.internal` names are answered inside WireGuard only. Two homes with the same addresses (192.168.1.x) need a name each, in the LAN address dialog of their proxies.

The name decides who can reach a host: `.lan` and `.home` your home network and WireGuard, `.internal` inside WireGuard only, anything else the internet. A service gets names under the domains of your connected DNS accounts or with one of these endings; the field offers them as you type and says who has a name already. For any other domain use an outside route. Beside a name in a Cloudflare account stands a cloud: orange sends its traffic through Cloudflare. **Service port** is a pair like in a Compose file, and one number means both sides.

### Supported services

**Supported services** in the sidebar is the one place for every app the hub can install, with where each may run:

| App | How many | Sign-in |
| --- | --- | --- |
| Forgejo | One per hub | Through Authentik |
| Grafana | One per hub; it collects every proxy's access log | Through Authentik |
| Authentik | One per hub, plus outposts on other servers | It is the sign-in |
| T3 Code | One per server | Authentik can stand in front of its public name |
| Garage | One per server, Podman only; an S3 server for your backups | Nobody signs in to it |

**Install** asks for the servers the rule allows and says why the others can't take it. An install is an ordinary service with pinned images and fresh secrets, in the project `Installed apps` (T3 Code in `AI`); its database is adopted, so the service's backups dump it once they are on. An app you wrote yourself shows up too, recognised by its image. The hub updates the Compose file of an install only while nobody edited it.

The project `Installed apps` was called `Apps` before. An update renames it once, and its address stays. If you have a project `Installed apps` already, both stay as they are and new installs go into that one. A project `Apps` that holds nothing the hub installed keeps its name.

A new **Forgejo** starts with registration closed, and the hub makes its admin: sign in with `ADMIN_USERNAME` and `ADMIN_PASSWORD` from the service's environment. One you installed earlier keeps its setting; its page warns when anyone can register.

**Garage** is the exception: it is no service but a unit of its own on the server. Installing it adds its bucket as the last backup destination. **Uninstall** on its page under **Supported services** stops it and drops the destination. Its files stay on the server, in `~/.local/share/rizzy-hub/s3/<name>.removed-<time>`, unless you tick the box that deletes them. If you only remove the destination under **S3 storage**, Garage keeps running and the hub can't uninstall it afterwards.

### Single sign-on

**Supported services > Authentik** opens **Single sign-on**, which sets up Authentik in one form: where it runs, its domain, and your admin account. Give it a domain: the hub signs in over https only. The setup can't be half done. The hub creates your admin, checks it, and deactivates Authentik's built-in `akadmin`; until that worked, nothing is connected. **The hub can't add or reset an admin later, so keep that password.** An Authentik from before this counts as incomplete: what is connected keeps working, and **Finish setup** is offered while nobody but `akadmin` has an account in it. Otherwise the only way is to start over.

When the setup is done, the hub connects itself, Grafana, Forgejo and T3 Code's public names. Apps and T3 Code names you add later follow within five minutes. Anything you disconnect stays off until you ask for it.

- **Who gets in:** every new connection has a group in Authentik with only your admin in it. Add people there. Connections made before groups existed are open to everyone in Authentik until you press **Reconnect** on them.
- **A sign-in in front of any site:** set it on the host. If Authentik can't be asked, the site answers 503 instead of opening. A new host made with a sign-in is closed until Authentik knows it. Only one that was already open to everybody can stay open while its sign-in is set up, for three minutes at most.
- **Outposts:** on a server with its own proxy, an outpost answers for the sign-ins there. With one proxy you don't need any.

**Signing in to the hub itself** is under **Settings > Accounts and sign-in**. Your own Authentik is set up there for you; any other OpenID Connect provider works too, but only for the hub, not for your apps. It needs a confidential client, the redirect address the form shows, and an RSA, EC or Ed25519 signing key (in Authentik, pick one, or it signs with HS256, which is refused). Link your account while unlocked, then the login page has a button for it. The hub never makes an account from a sign-in. SAML and SCIM aren't supported.

You can turn password logins off there. If the provider then stops working, run this on the hub's machine as the user that runs the hub:

```sh
podman exec rizzy-hub rizzy-hub hub:sso-off
```

### Alerts

The hub looks at every machine every five minutes and tells you when a server or its container engine stops answering, a disk is 90% full, a container that should run doesn't, a certificate ends within 14 days, a deploy or backup fails or misses a destination, or a service, a database or the hub itself was not backed up when it should have been: a missed night, a backup grown too old, no storage, or a storage that stopped answering. It tells you once, after two bad looks, and once more when it is over. Something that keeps coming and going is told once more and then left alone.

Messages show under the bell and on **Notifications** (kept 90 days, 500 at most), and go to the channels you add in its **Channels** tab: ntfy, Telegram, Discord or a webhook. Each channel picks what it hears about and has a test button. What can't be delivered is tried again for a day.

Service status comes from the same look, so "Healthy" means its containers run, not that the last deploy worked. Alerts need the scheduler unit to run.

### T3 Code

**Supported services > T3 Code** lists the servers that have [T3 Code](https://github.com/pingdotgg/t3code). **Install** puts it (with Claude Code and Codex, or the coding agents you pick there) on one or more servers as an ordinary service in the `AI` project, bound to the server's WireGuard address and served over HTTPS on its `.internal` name. You sign in to Claude or ChatGPT inside T3 Code yourself, so the hub never sees vendor tokens. The first instance is the main one (**Make main** switches it). The hub links the main instance to every other one with T3 Code's linked environments (`t3 environment link`, full access), so the main instance's agents can work on every server. T3 Code sends link credentials only over HTTPS, so this needs a proxy; if the hub has none, the install puts one on the gateway. **Open** signs the browser in with a one-time pairing link. **Uninstall** takes it off a server and keeps its volumes and backups unless you say otherwise. A `.internal` address opens only from a device in WireGuard that trusts the hub's authority. Add a public or LAN domain to the service to open it from anywhere else.

## Run it for development

You need Rust 1.99+ and Node 22+. On a fresh clone:

```sh
npm run dev
```

That's the whole thing. Before starting, it runs `scripts/setup.sh --dev`, which installs npm packages, creates `.env` from `.env.example` (SQLite, so no database server is needed), generates `APP_KEY` and runs the migrations. Each step skips itself once it's done, so later runs go straight to starting the server, the queue worker, the scheduler and Vite.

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

**Update:** run the installer again. It pulls the newest image, refreshes the units and restarts the hub, and the database migrates itself on start.

The hub listens on `127.0.0.1:8000`. Reach it over Tailscale, WireGuard or a reverse proxy with HTTPS. Passkeys need HTTPS (or `localhost`), and `APP_URL` must be the address your browser uses. Don't expose it to the open internet.

**Behind a proxy**, the hub believes only the proxies in `HUB_TRUSTED_PROXIES` about who the visitor is. The installer sets it to Podman's own network while the port listens on localhost only. After you publish the port on another address, run the installer again (it checks) or remove `HUB_TRUSTED_PROXIES` from `hub.env`; otherwise visitors can make up their address. The installer refreshes the unit files, so a port you changed in `rizzy-hub.container` has to be changed again afterwards.

`rizzy-hub-scheduler` runs `schedule:work`: scheduled backups, the nightly check of the S3 destinations, automatic updates, the nightly cleanup, health checks and alerts, certificate renewal, and carrying on what a restart cut off. Without it, only "Back up now" works.

### Commands

In production, `podman exec rizzy-hub rizzy-hub <command>`; from a checkout, `cargo run -- <command>`.

| Command | What it does |
| --- | --- |
| `hub:backup` | Backs up the hub itself now. Needs a recovery key and an S3 destination; refuses while another hub backup runs |
| `hub:restore` | Restores the hub on a fresh machine, see [Restoring the hub](#restoring-the-hub) |
| `hub:sso-off` | Lets passwords log in again when the sign-in provider is down |
| `hub:backup-plans` | Lists how each service is backed up and how many backups it has. Changes nothing |

## Backups

A service is backed up only if you switch it on, on its **Backups** tab. Then every named volume its Compose file declares is backed up; host paths (bind mounts) and external volumes are not, and the service page says so. Backups need at least one S3 destination (`/s3`).

1. Its databases are dumped, the service's running containers stop, each volume is exported and gzipped onto the hub's disk under `HUB_DATA_DIR/backups`, and the containers start again. Downtime is the copy, not the upload.
2. The archives go to every destination, one after another in priority order. A backup counts once one destination holds it; each copy shows its own status, and a backup that missed a destination is marked Partial.
3. After a good backup, backups older than the newest *Keep* are deleted from every destination. Uploaded ones are never deleted by themselves.

**The settings have three levels:**

| Level | Where | What it says |
| --- | --- | --- |
| The hub | `src/config/backups.rs`, fixed | Off, daily, 03:00, keep 3 |
| Project | **Backup settings** in its menu. Copied from the hub's once, when the project is made | Whether *new* services start with backups on, and schedule, hour and number for the services that follow it |
| Service | Its **Backups** tab | On or off, and either the project's settings or its own |

The schedule is daily or weekly, with an hour in the hub's timezone (`HUB_TIMEZONE`, else the machine's; the Quadlet units pass the host's with `Timezone=local`). The scheduler checks every 15 minutes and starts a backup within four hours after that hour; a night the hub was down is skipped, never caught up in the middle of the day. A backup copies what the last good deploy ran, not an edit nobody deployed.

**How well it is backed up** stands on that tab and, for all services and databases, on **Backups**: Protected, Partial, Missed, Too old, Failed or Nowhere to go, with the reason. The bell tells you too. A stopped service raises no alarm.

**Restore.** The hub downloads everything, reads it to the end and unpacks it beside the present data. Only then do the files change places, and the service is deployed again, on the same or another server. A restore that fails before that changes nothing; the disk needs room for both. Before you confirm, the hub compares the backup with the service: its Compose file or repository, volumes, databases and images. A small difference is a warning you can pass. A big one, such as other volumes or a backup of another service, says exactly what doesn't fit, and its button works after 8 seconds.

**Download and upload.** A backup downloads as one `.tar`, **unencrypted** and without the service's variables, so copy those separately if you move. **Upload a backup** brings it to any service, on this hub or another; it is compared the same way, goes to your S3 destinations and is never counted, deleted or restored by the schedule. An upload survives a closed dialog and goes on after the next unlock. Single dumps can be downloaded, not loaded.

To replace a machine: change the server's real address, authorize the hub's key, check it, connect WireGuard, then use **Restore all** under **Setup and restore** on the server page. It leaves out services whose backup doesn't fit and names them.

### Managed databases

A project's own databases have a schedule of their own on their page (daily, weekly or off; daily at 03:00, keep 7, by default) and follow no project settings. A backup is a dump taken with the engine's tool (`mariadb-dump`/`mysqldump --single-transaction`, `pg_dumpall`, `mongodump --archive --gzip`) while the database runs, so nothing stops. **Restore this backup** downloads the dump, removes the container and its data volume, starts the engine again so it initialises an empty volume with the same credentials, waits for it, and loads the dump. Everything written after the dump is gone. Databases found in a service's Compose file are dumped with that service's backups and restored with its volumes. A password kept in a file (`POSTGRES_PASSWORD_FILE` and the like) works.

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
  ghcr.io/lyuksovannyy/rizzy-hub:latest rizzy-hub hub:restore --endpoint … --bucket … --region … --access-key … \
  --recovery-key-file /recovery-key.txt --env-file /hub.env
systemctl --user start rizzy-hub rizzy-hub-scheduler
```

It downloads the newest bundle (`rizzy-hub-self/latest`, or `--object`), restores `HUB_DATA_DIR`, loads the database and writes the old `APP_KEY` into `hub.env`. Then log in as before and use **Restore all** (server page, **Setup and restore**) for each server whose machine was lost too. Without the hub at all, a bundle still opens by hand: `age -d -i recovery-key.txt hub-….tar.gz.age | tar xz`.

## Settings (`.env`)

| Variable | Default | Meaning |
| --- | --- | --- |
| `HUB_UNLOCK_IDLE_MINUTES` | `60` | Idle time before full access locks |
| `HUB_UNLOCK_MAX_HOURS` | `12` | Hard cap on one unlock |
| `HUB_DATA_DIR` | `storage/app/private` | SSH and WireGuard keys, `known_hosts`, icons of containers, and backups and uploads on their way to the storage |
| `HUB_T3_IMAGE` / `HUB_T3_VERSION` | `node:22-bookworm` / `0.1.16` | T3 Code image and pinned `t3` version for new installs |
| `HUB_TIMEZONE` | the machine's | Timezone of the hours of backups, automatic updates and the cleanup, and of the times shown, such as `Europe/Berlin` |
| `HUB_DB_CONTAINER` | `rizzy-mariadb` | The container running the hub's own MariaDB, for the hub backup |
| `HUB_BACKUP_HOUR` / `HUB_BACKUP_KEEP` | `2` / `14` | When the hub backs itself up, and how many of those to keep |
| `HUB_ACME_DIRECTORY` | Let's Encrypt | Where wildcard certificates come from. Empty turns them off |
| `HUB_TRUSTED_PROXIES` | none | Reverse proxies in front of the hub, as addresses or networks separated by commas. `*` and `/0` are refused |
| `HUB_PODMAN` | `podman` | The program that runs containers on the hub's own machine |
| `HUB_GIT` | `git` | The program that reads public repositories by their address. The image has it; without the image it must be on `PATH` |
| `HUB_NAME_MOVE_SECONDS` | `65` | How long a proxy you remove goes on serving `.lan`, `.home` and `.internal` names after the DNS servers lead elsewhere |
| `HUB_DEPLOY_WATCH_SECONDS` | `5` | How long a deployed container without a health check has to stay up, from its first start, before its deploy counts as good. One that restarted needs three times as long, and all together get twelve times |

The hours of automatic updates and the cleanup are on **Settings > Maintenance**. What backups of new projects start with is fixed in `src/config/backups.rs`.

## Layout

- `src/`: the Laravel for Rust app (routes, handlers, models, the unlock middleware in `src/http/middleware/unlock_gate.rs`, unlock logic in `src/support/unlock.rs`).
- `crates/hub-ops/`: Podman, SSH, host stats and the setup scripts. It does **not** depend on the framework, so a breaking beta release can't reach it. Commands are spawned with argument vectors. Container names are checked against Podman's character set before they're passed to a remote shell, and every remote argument is single-quoted.
- `resources/js/`: Inertia + React + Tailwind pages.
- `tests/`: feature tests, among them the route-tier walk (a login alone never reaches full access).
- `DESIGN.md`: the design standards every page follows. `HANDOFF.md`: the state of the project for whoever works on it next.

## Known gaps (on purpose, for now)

- Services from container labels show up on the startpage for the hub's own machine only.
- Your own versions of repository files can't be mounted into a container; they count for the Compose file and for builds.
- Containers the hub didn't deploy are told when a newer image is out, not updated.
- A service with a fixed port or a writable volume is away for a moment at every redeploy, because the old and the new container can't share them. Requests failed for 2 seconds at most when it was measured; an app that is slow to start is away for longer. With a writable volume a version that doesn't work is only found out in that time, so it can last a minute or so.
- Removing a service removes its deployment history too.
- Private registries: the hub has no place for their credentials, so their images can't be updated automatically either. Compose limits on CPU and memory are ignored with a warning.
- Every account is an equal workspace with full access, and any account can delete any other but the last. That makes accounts a convenience, not a security boundary. The hub can't reset a forgotten password.
- SSH keys sit unencrypted on disk under `HUB_DATA_DIR` (mode 600).
