# Laravel for Rust Application

New to this repo? Read `HANDOFF.md` first: project state, the owner's decisions, open work and known traps. Touching the interface? `DESIGN.md` is binding.

This is a full-stack Laravel for Rust application with an Inertia + React + TypeScript + Tailwind frontend.

## Project Layout

- `src/app.rs` — Application configuration (`Application::configure()`), migrations, auth, routing, and middleware.
- `src/routes/` — Route definitions (`web.rs`, `api.rs`, `channels.rs`).
- `src/http/handlers/` — Request handlers organized by resource.
- `src/http/middleware/` — Application middleware (including `HandleInertiaRequests`).
- `src/models/` — Database models and factories.
- `src/config/` — Application configuration structs.
- `src/console/` — Console commands.
- `src/events/` & `src/listeners/` — Application events and listeners.
- `database/migrations/` — SQL migrations.
- `resources/js/pages/` — Inertia React page components.
- `tests/` — Feature and direct component tests (`#[laravel::test]`).

## Commands

- Run tests: `cargo test` (filter by name, e.g. `cargo test posts`)
- Run app commands: `laravel <command>` (e.g. `laravel route:list`, `laravel list`, `laravel migrate`), or `cargo run -- <command>` if the `laravel` CLI is not installed
- Lint Rust: `cargo clippy --all-targets`
- Format Rust: `cargo fmt`
- Run frontend tests: `npm test`
- Typecheck frontend: `npm run types:check`
- Lint/format frontend: `npm run check` / `npm run check:fix`
- Build frontend assets: `npm run build` (or `npm run build:ssr` for SSR)

## Conventions

- Check the installed framework docs first. Never guess Laravel for Rust APIs from Laravel PHP or other Rust frameworks—use the `writing-laravel-rust-apps` skill to locate and read the exact Markdown docs for the installed `laravel-rust` version.
- Check sibling files before adding new code and match the application's existing patterns. Be disciplined about creating new folders—organize cleanly by domain, keep a model's factory and policy in the same file as the model, and group small sets of events or listeners together rather than splitting every type into its own file.
- Keep handlers lean and resource-oriented, using standard CRUD actions (`index`, `show`, `create`, `store`, `edit`, `update`, `destroy`). When an operation doesn't fit those verbs, create a focused sub-resource handler module rather than adding custom verb functions to an existing resource.
- Write expressive, direct, idiomatic Rust. Favor clear domain names, short cohesive functions, and shallow structure over layers of indirection (no speculative repositories or abstract wrappers). Use comments sparingly—only for a non-obvious *why*, never to narrate what the code does.
- Keep tests straightforward and focused on app behavior. Write HTTP feature tests (`app.get`, `app.post`, etc.) with subsystem fakes (`queue::fake`, `mail::fake`, etc.), and test jobs, listeners, and scheduled logic directly in their own test files. Verify changes with real tests rather than throwaway scripts, and do not test framework behavior itself.

## Skills

Load the relevant skill under `.agents/skills/` when working on these areas:

- `writing-laravel-rust-apps` — Locating version-matched framework docs, application structure, resource handlers, action functions, and Rust style.
- `database-and-models` — Models, typed queries, relationships, forward-only migrations, schema builder, and factories.
- `validation-and-input` — Typed request bodies (`Valid<T>`), query structs (`Query<T>`), authorization hooks, and custom rules.
- `auth-and-authorization` — Session/request authentication, auth pages, `#[policy]` structs, and permission checks.
- `queues-and-workflows` — Queued jobs, durable workflows, events, listeners, and scheduled tasks.
- `testing-laravel-rust-apps` — Writing feature tests, database/factory/seeder setup, faking subsystems, and testing jobs and scheduled code directly.
- `inertia-frontend` — Building Inertia v3 + React + TypeScript pages, forms, shared props, and Vite Plus assets.
- `upgrading-laravel-rust` — Upgrading `laravel-rust` to the latest release and applying applicable changes from the bundled `docs/upgrade.md`.

## Rizzy Hub rules

- Three route tiers in `src/routes/web.rs`: guest, signed in (startpage), unlocked (`unlocked()` group). Anything that touches a server, an agent or another account goes in the unlocked tier, in its area's file under `src/routes/web/`. `tests/route_tiers.rs` lists every route of every tier and method.
- Podman, SSH and host code lives in `crates/hub-ops` and must never import `laravel`. Spawn commands with argument vectors; never build shell strings from user input.
- The hub's own machine runs rootless Podman. A remote server runs Podman or Docker (`servers.runtime`); every difference between their command lines belongs in `hub_ops::Runtime`, nowhere else. Remote servers use one method: SSH to a non-root user. A server's address lives only on its `servers` row.
- Every remote server joins the hub's WireGuard network (one gateway, everyone else dials it) and keeps its `wg_address` for life; apps address servers by that, never by the real IP. The only root access the hub has is `sudo -n /usr/local/sbin/rizzy-wg`, and that helper must keep refusing config keys that run commands.
- Secrets never go into a process's arguments, a log or old input: environments and scripts reach an engine on stdin (`run_env`, `exec_with_input`), and a form field that takes one is named in `SECRET_FIELDS` (`src/app.rs`).
- The hub's own engine is `Hub::containers()` and nothing else, so tests never reach a real one. Never call an engine's `prune`.
- A long operation is claimed before it starts, asks whether it still owns its row before each step, and ends only through its module's `finish()` (`support/operations.rs`).
- Anything written into Authentik takes a `ReadyAuthentik`. A guard goes on through `support::guards` only and must fail closed: no answer means 503, never an open site.
- Labels have one scheme, `hub_ops::labels`. The hub writes `rizzy.stack`, `rizzy.service`, `rizzy.database` and `rizzy.helper` and ignores them in a Compose file; `rizzy.source` marks the volume a build reads. A person writes `rizzy.name`, `rizzy.icon`, `rizzy.update`, `rizzy.url` and `rizzy.group`. No environment variables for display.
- A Compose file is edited as text (`hub_ops::compose_edit`), never written back from a parsed value: comments and layout belong to the person.
- Saving a name, look or setting of a service keeps `updated_at` (name it in the `update!`): live status ignores every look at the containers older than it.
- A deploy removes an old container only through `support/rollouts.rs`, once every new one is proven; there is no setting for it. What another process needs to finish or undo it stands in `Deployment.held`: never end or delete a row that has it, except through `rollout_recovery`. Containers are found by name or id, not by the first label match, and a `next.` one may be the only one that serves.
- Before a volume is copied, replaced or removed: `Containers::remove_helpers`, then `hub_ops::Standstill`, never `is_running()`. A deploy ends open files with `close_files` instead: another service's backup may be reading a volume they share. A helper is what `labels::is_helper` says, never the label alone.
- Backup settings have three levels: `src/config/backups.rs`, the project's copy, the service. Only `support::backup_plans::plan_of` reads a service's. Whether something is backed up well is `support::backup_standing`'s to say.
- Which proxy serves a name is `routing::proxy_for`'s to say, who may have a name `proxies::check_new_name`'s, whether a port may be used `proxy_ports`'s, also in the browser's live answer. A proxy is removed only through `support::proxy_removals`.
- Anything a page asks for by itself must not keep the hub unlocked: `usePoll`, `reloadUnattended()`, or the `X-Hub-Poll` header.
- Every page follows `DESIGN.md`. Every list of records is a `DataList` (`resources/js/components/ui/list/DataList.tsx`) that declares its columns, filters and, when it holds more than one kind of thing, a default grouping; never hand-build a table, a toolbar or paging. The same goes for what `HANDOFF.md` lists under "Shared parts": every search is a `SearchField`, every date a `Time`, every status a `Status`, every name of a project, service or server an `EntityName` or `MachineName`, of a container a `ContainerName`.
- A button that deploys a service asks first when this browser has a draft of it: `DeployDraftDialog` on its page, `confirmDraft` (`lib/deployDraft.ts`) elsewhere.
- `laravel-rust` is pinned with `=`; upgrade deliberately with the `upgrading-laravel-rust` skill.
- Run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `npm test`, `npm run check` and `npm run types:check` before pushing.
