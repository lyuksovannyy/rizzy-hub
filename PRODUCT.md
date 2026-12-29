# Product

<!-- impeccable:product-schema 1 -->

> Captured on 2026-12-15 by `/impeccable init` from the README, the routes and the project brief, and confirmed by the owner the same day.

## Platform

web

## Users

One person, the owner of a small self-hosted fleet: a hub machine plus a few remote servers and VPSes (homelab and cloud). They open Rizzy Hub dozens of times a day as their browser's new-tab page, and a few times a day to deploy, restart, read logs or check a server. Other accounts on the same hub are equal workspaces for people the owner trusts, not a separate audience. The owner writes names, notes and bookmarks in both Latin and Cyrillic.

## Product Purpose

Rizzy Hub replaces three self-hosted tools with one: a browser startpage (a grid of widgets the owner arranges: search, bookmarks, services found from container labels, machine load), a workspace for the owner's AI coding agents (T3 Code on each server), and a small Podman-first control plane (projects, Compose services with safe redeploys, rollback and automatic updates, containers, images and volumes with their files, servers, hosts and domains, backups, alerts, single sign-on, and one catalog of supported apps). Success is the owner never needing a separate startpage, PaaS dashboard or SSH session for routine work, and never exposing server control to the everyday browser session.

## Positioning

A two-tier privilege model in one interface: a long-lived, low-privilege startpage session that can never touch a server, and a short-lived "unlocked" tier (password, authenticator code or passkey, never a single sign-on) that locks after one hour idle or twelve hours at most and is always visibly marked. Deployed services appear on the startpage on their own. Every remote server joins the hub's WireGuard network and is addressed by its WireGuard address.

## Operating Context

- Everyday tier: a new tab in the browser, glanced at for seconds; search, a bookmark, a service tile, a load bar.
- The startpage is a free widget grid: each widget's position and size are stored as fractions of the page on a 24×24 grid, moved by a grip and resized from any corner, never overlapping. New accounts start with search and bookmarks only; phones stack widgets in reading order.
- Alerts reach the owner away from the panel (ntfy, Telegram, Discord or a webhook); the bell and the notifications page answer "what happened last night" once unlocked.
- Unlocked tier: focused operations sessions, mostly on a desktop browser, sometimes on a phone to check status or restart something.
- Long-running work (deploys, backups, setup scripts) runs in the background and writes step-by-step logs the owner watches on the page.
- The hub's own machine and parts run rootless Podman. A remote server runs Podman or, for the owner's own projects, Docker. One non-root SSH user per remote server, no root except one WireGuard helper.

## Capabilities and Constraints

- Stack: Laravel for Rust (pinned beta) with Inertia v3, React 19, TypeScript and Tailwind CSS v4. Components are shadcn/ui on Base UI (`components.json`, style `base-nova`), copied into `resources/js/components/ui/base` and restyled; the app's own components in `resources/js/components/ui` wrap them.
- Catalog: one page, Supported services, lists every app the hub can install, each with a placement rule it enforces (one per hub: Forgejo, Grafana; one per server: T3 Code, Garage; one core with outposts: Authentik) and the reason a machine can't take it. A supported app never gets a sidebar entry just for existing: T3 Code and Single sign-on are reached from there. What is installed lands in the project "Installed apps", T3 Code in "AI".
- Sign-in: password, or an OpenID Connect provider an account linked itself to. Accounts are never created or matched by email. The hub's own Authentik is set up completely or not at all, and connects the hub, its apps and T3 Code's public names by itself. A guard that can't be answered closes the site.
- Navigation: seven sidebar entries (Home, Projects, Supported services, Containers, Servers, Network, Backups) and Settings; what is touched once a year is a Settings tab. The search (Ctrl+K) finds everything that has a name.
- Undo: a service returns to what an earlier deploy ran (images, Compose file, variables), never its data, and says so before it does. A deploy replaces the running containers only once the new ones are proven; if it fails, the new ones are removed and the old ones go on. No setting switches that off.
- Sources: a service's Compose file is written in the panel, or comes from a repository of a connected account or a public Git address; any file of a repository can be replaced by the owner's own version. The text of the file is the only truth, and every form on it edits that text.
- Backups are opt-in per service, with settings in three levels (fixed defaults, project, service). The panel says for each service how well it is backed up. A backup knows what it belongs to, and one that doesn't fit is restored only after a warning and a wait.
- By itself the hub changes only what somebody switched on for a container (automatic updates) and deletes only what its own work left behind and, if switched on, untagged images (cleanup).
- Names: who can reach a host follows from its name (`.internal`, `.lan` and `.home`, or a domain of the owner's), and the hub picks the proxy.
- Appearance is user-configurable at runtime: dark or light theme, accent colour (presets or any hex, contrast-corrected server-side in `src/support/colors.rs`), corner radius, font, icon style, background image with dim, panel name and favicon. Every design token must keep working under all of these.
- Terminology: project, service (one Compose file on one machine), container, server, machine ("this machine" is the hub), unlock / lock, startpage, app (one from the catalog, installed or not; "Supported services" is only the name of the page that lists them), deploy, roll back, automatic update, override (the owner's own version of a repository's file), Healthy (the word for a workload that is fine; never "Running"), draft (Compose or environment text kept in this browser and not saved yet; nothing else is called that), host (a name a proxy answers), middleware (a rule a proxy applies to a host's requests before they reach the service), outpost, connect / reconnect / disconnect (something and Authentik; only the code says wire).
- Visual reference: the owner's "Dokploy panel" design in Claude Design (15 Dec 2026): neutral near-black and near-white greys, Geist and Geist Mono, a floating sidebar card and an inset page panel, white-on-black pill buttons (the inverted text colour, not the accent), pill tabs and badges, 16px cards with a top hairline of light, frosted menus. The accent appears as active nav icons, links and one soft glow at the top of the page. shadcn on Base UI supplies the behaviour.

## Brand Commitments

- Name: Rizzy Hub; the panel name and favicon can be replaced by the owner, so the product must not depend on its own wordmark.
- Voice: plain, exact and operational. Copy names the real command, scope or risk (token scopes, what a script does as root, data-loss warnings) instead of soothing generalities.
- The unlocked state is always visible (the unlock badge with its idle countdown).
- The startpage's read-only widgets show their data while locked; each widget that could show something private can hide it while locked (the hub then never sends it), and customizing needs an unlock.
- Unlocking never leaves the page: it is one dialog over the current page, or over a placeholder of the locked page that was asked for.

## Evidence on Hand

- README.md describes every feature and its limits; DESIGN.md holds the binding design standards.
- Gemini design audits from 2026-12-13 (project library: gemini-design-audit-summary.md and -detail.md), scored 5.5/10, and the chosen UX rethink (redesign/design.md).
- No testimonials, metrics or user research beyond the owner's own use; do not invent any.

## Product Principles

1. Privilege is visible and short-lived: nothing that touches a server, an agent or another account is reachable without unlocking, and the UI never hides which tier you are in.
2. Tell the operator the truth: show the exact command, log, status and reason a control is disabled, rather than a friendly abstraction.
3. The startpage is fast and quiet; it is opened far more often than anything else and must never feel like an admin console.
4. One way to do each thing: one connection method, one address per server, one list, one page for all apps. The UI mirrors that by offering one obvious path, not options.
5. The owner's look wins: themes, accents and fonts are theirs, so the design system works through tokens, never hard-coded colour.

## Accessibility & Inclusion

WCAG 2.2 AA for contrast and keyboard use in both themes and with any accent the owner picks; 44px touch targets on coarse pointers; `prefers-reduced-motion` respected; Latin and Cyrillic text must wrap without overflow down to a 390px phone.
