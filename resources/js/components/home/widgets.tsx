import { Form, Link, router, usePage } from '@inertiajs/react';
import { useEffect, useMemo, useRef, useState } from 'react';

import StatusDot, { ServerStatus, statusLabel } from '@/components/StatusDot';
import Icon from '@/components/ui/Icon';
import Time from '@/components/ui/Time';
import type { Service, SharedProps } from '@/types';

export interface Bookmark {
    uuid: string;
    title: string;
    url: string;
    category: string;
}

export interface Panel {
    uuid: string;
    title: string;
    url: string;
    height: number;
}

export interface HostStats {
    hostname: string;
    uptime_secs: number;
    load: [number, number, number];
    cpus: number;
    memory_total_bytes: number;
    memory_available_bytes: number;
    disk_total_bytes: number;
    disk_available_bytes: number;
}

export interface ServerRow {
    uuid: string;
    name: string;
    host: string;
    status: string;
}

const gib = (bytes: number) => `${(bytes / 1024 ** 3).toFixed(1)} GiB`;

function uptime(seconds: number): string {
    const days = Math.floor(seconds / 86400);
    const hours = Math.floor((seconds % 86400) / 3600);
    return days > 0 ? `${days}d ${hours}h` : `${hours}h ${Math.floor((seconds % 3600) / 60)}m`;
}

function groupBy<T>(items: T[], key: (item: T) => string): [string, T[]][] {
    const groups = new Map<string, T[]>();
    for (const item of items) {
        groups.set(key(item), [...(groups.get(key(item)) ?? []), item]);
    }
    return [...groups.entries()];
}

export function SearchWidget({ searchUrl }: { searchUrl: string }) {
    function search(event: React.FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const value = new FormData(event.currentTarget).get('q');
        const query = typeof value === 'string' ? value.trim() : '';
        if (query) {
            window.location.href = searchUrl.replace('{query}', encodeURIComponent(query));
        }
    }

    return (
        <form onSubmit={search} className="relative">
            <Icon name="search" size={18} className="absolute top-1/2 left-4 -translate-y-1/2 text-fg-subtle" />
            <input
                name="q"
                aria-label="Search the web"
                className="input py-3 pl-11 text-base"
                placeholder="Search the web…"
                autoFocus
                autoComplete="off"
            />
        </form>
    );
}

export function ClockWidget() {
    const { auth } = usePage<SharedProps>().props;
    const [now, setNow] = useState(() => new Date());

    useEffect(() => {
        const timer = window.setInterval(() => setNow(new Date()), 1000);
        return () => window.clearInterval(timer);
    }, []);

    const hour = now.getHours();
    const greeting =
        hour < 5 ? 'Good night' : hour < 12 ? 'Good morning' : hour < 18 ? 'Good afternoon' : 'Good evening';

    return (
        <div className="space-y-1">
            <div className="text-4xl font-semibold tracking-tight tabular-nums">
                {now.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })}
            </div>
            <div className="text-sm text-fg-muted">
                {now.toLocaleDateString(undefined, { weekday: 'long', day: 'numeric', month: 'long' })}
            </div>
            <div className="truncate text-sm text-fg-subtle" title={auth?.name}>
                {greeting}
                {auth ? `, ${auth.name}` : ''}
            </div>
        </div>
    );
}

export function ServicesWidget({ services, error }: { services: Service[]; error: string | null }) {
    const groups = useMemo(() => groupBy(services, (s) => s.group), [services]);

    if (groups.length === 0) {
        return (
            <p className="text-sm text-fg-subtle">
                {error ? `Local Podman: ${error}` : 'Deployed services with a web address show up here.'}
            </p>
        );
    }

    return (
        <div className="space-y-3">
            {groups.map(([group, items]) => (
                <div key={group} className="space-y-1.5">
                    <h3 className="text-xs text-fg-subtle">{group}</h3>
                    <div className="grid grid-cols-[repeat(auto-fill,minmax(10rem,1fr))] gap-2">
                        {items.map((service) => (
                            <a
                                key={service.url}
                                href={service.url}
                                title={`${service.name}\n${service.url}`}
                                className="tap flex min-w-0 items-center gap-2 rounded-lg border border-line bg-bg/40 px-3 py-2 text-sm hover:border-accent-ink/50 hover:bg-surface-2"
                            >
                                <span
                                    className={`h-2 w-2 shrink-0 rounded-full ${service.running ? 'bg-success' : 'bg-fg-subtle'}`}
                                />
                                <span className="truncate">{service.name}</span>
                            </a>
                        ))}
                    </div>
                </div>
            ))}
        </div>
    );
}

export function BookmarksWidget({ bookmarks, editing }: { bookmarks: Bookmark[]; editing: boolean }) {
    const groups = useMemo(() => groupBy(bookmarks, (b) => b.category), [bookmarks]);
    const [adding, setAdding] = useState(false);
    const showForm = editing || adding;

    return (
        <div className="space-y-3">
            {groups.length === 0 && !showForm && <p className="text-sm text-fg-subtle">No bookmarks yet.</p>}
            <div className="grid grid-cols-[repeat(auto-fill,minmax(12rem,1fr))] gap-4">
                {groups.map(([category, items]) => (
                    <div key={category} className="min-w-0 space-y-1">
                        <h3 className="truncate text-xs text-fg-subtle" title={category}>
                            {category}
                        </h3>
                        {items.map((bookmark) => (
                            <div key={bookmark.uuid} className="group flex min-w-0 items-center gap-2">
                                <a
                                    href={bookmark.url}
                                    title={`${bookmark.title}\n${bookmark.url}`}
                                    className="tap-line block truncate text-sm text-fg hover:text-accent-ink"
                                >
                                    {bookmark.title}
                                </a>
                                {showForm && (
                                    <Link
                                        href={`/bookmarks/${bookmark.uuid}`}
                                        method="delete"
                                        as="button"
                                        aria-label={`Remove ${bookmark.title}`}
                                        preserveScroll
                                        className="tap ml-auto shrink-0 rounded p-0.5 text-fg-subtle hover:text-danger"
                                    >
                                        <Icon name="close" size={14} />
                                    </Link>
                                )}
                            </div>
                        ))}
                    </div>
                ))}
            </div>
            {showForm ? (
                <Form
                    action="/bookmarks"
                    method="post"
                    resetOnSuccess
                    options={{ preserveScroll: true }}
                    className="grid gap-2 sm:grid-cols-[1fr_2fr_1fr_auto]"
                >
                    {({ errors, processing }) => (
                        <>
                            <input name="title" className="input" placeholder="Title" aria-label="Title" />
                            <input name="url" className="input" placeholder="https://…" aria-label="Address" />
                            <input name="category" className="input" placeholder="Group (General)" aria-label="Group" />
                            <button className="btn" disabled={processing}>
                                Add
                            </button>
                            {(errors.title || errors.url) && (
                                <p className="error sm:col-span-4">{errors.title ?? errors.url}</p>
                            )}
                        </>
                    )}
                </Form>
            ) : (
                <button
                    type="button"
                    onClick={() => setAdding(true)}
                    className="tap inline-flex items-center gap-1 text-xs text-fg-subtle hover:text-fg"
                >
                    <Icon name="add" size={14} /> Add bookmark
                </button>
            )}
        </div>
    );
}

function Meter({ label, used, total }: { label: string; used: number; total: number }) {
    const percent = total > 0 ? Math.round((used / total) * 100) : 0;

    return (
        <div>
            <div className="flex justify-between gap-2 text-xs text-fg-muted">
                <span>{label}</span>
                <span className="tabular-nums">
                    {gib(used)} / {gib(total)}
                </span>
            </div>
            <div className="mt-1 h-1.5 overflow-hidden rounded-full bg-surface-2" title={`${percent}%`}>
                <div
                    className={`h-1.5 rounded-full transition-[width] duration-[var(--motion-slow)] ${percent > 85 ? 'bg-danger' : 'bg-success'}`}
                    style={{ width: `${percent}%` }}
                />
            </div>
        </div>
    );
}

export function MachineWidget({ host }: { host: HostStats }) {
    return (
        <div className="space-y-3">
            <div className="truncate text-xs text-fg-subtle" title={host.hostname}>
                {host.hostname} · {host.cpus} CPUs · up {uptime(host.uptime_secs)}
            </div>
            <div className="grid grid-cols-3 gap-2 text-center">
                {host.load.map((value, index) => (
                    <div key={index}>
                        <div className="text-lg font-semibold tabular-nums">{value.toFixed(2)}</div>
                        <div className="text-xs text-fg-subtle">load {[1, 5, 15][index]}m</div>
                    </div>
                ))}
            </div>
            <Meter
                label="Memory"
                used={host.memory_total_bytes - host.memory_available_bytes}
                total={host.memory_total_bytes}
            />
            <Meter
                label="Disk /"
                used={host.disk_total_bytes - host.disk_available_bytes}
                total={host.disk_total_bytes}
            />
        </div>
    );
}

export function ServersWidget({ servers }: { servers: ServerRow[] }) {
    if (servers.length === 0) {
        return <p className="text-sm text-fg-subtle">No remote servers yet. Add them under Servers.</p>;
    }

    return (
        <ul className="divide-y divide-line">
            {servers.map((server) => (
                <li key={server.uuid} className="flex min-w-0 items-center gap-3 py-2 text-sm">
                    <span className="truncate" title={server.name}>
                        {server.name}
                    </span>
                    <span className="hidden truncate text-fg-subtle sm:inline" title={server.host}>
                        {server.host}
                    </span>
                    <span className="ml-auto shrink-0">
                        <ServerStatus status={server.status} />
                    </span>
                </li>
            ))}
        </ul>
    );
}

export function NotesWidget({ note }: { note: string | null }) {
    const [value, setValue] = useState(note ?? '');
    const [state, setState] = useState<'saved' | 'typing' | 'saving'>('saved');
    const timer = useRef<number>(undefined);

    const save = (text: string) => {
        setState('saving');
        router.put(
            '/home/note',
            { note: text },
            { preserveScroll: true, preserveState: true, only: ['note'], onFinish: () => setState('saved') },
        );
    };

    return (
        <div className="space-y-1">
            <textarea
                aria-label="Notes"
                value={value}
                maxLength={5000}
                rows={6}
                placeholder="Jot something down. It saves as you type."
                onChange={(event) => {
                    setValue(event.target.value);
                    setState('typing');
                    window.clearTimeout(timer.current);
                    const text = event.target.value;
                    timer.current = window.setTimeout(() => save(text), 800);
                }}
                className="input resize-y bg-bg/40 text-sm"
            />
            <div className="text-right text-xs text-fg-subtle" aria-live="polite">
                {state === 'saved' ? 'Saved' : state === 'saving' ? 'Saving…' : ''}
            </div>
        </div>
    );
}

export function PanelsWidget({ panels, editing }: { panels: Panel[]; editing: boolean }) {
    return (
        <div className="space-y-3">
            {panels.length === 0 && !editing && (
                <p className="text-sm text-fg-subtle">
                    Embed a Grafana panel or any page that allows it. Customize to add one.
                </p>
            )}
            {panels.map((panel) => (
                <div key={panel.uuid} className="space-y-1">
                    <div className="flex items-center gap-2">
                        <h3 className="truncate text-xs text-fg-subtle" title={panel.title}>
                            {panel.title}
                        </h3>
                        <a
                            href={panel.url}
                            target="_blank"
                            rel="noreferrer"
                            title={`Open ${panel.url} in a new tab`}
                            className="tap gap-1 text-xs text-fg-subtle hover:text-fg"
                        >
                            <Icon name="link" size={12} />
                            <span className="sr-only">Open {panel.title} in a new tab</span>
                        </a>
                        {editing && (
                            <Link
                                href={`/panels/${panel.uuid}`}
                                method="delete"
                                as="button"
                                preserveScroll
                                aria-label={`Remove ${panel.title}`}
                                className="tap ml-auto text-fg-subtle hover:text-danger"
                            >
                                <Icon name="close" size={14} />
                            </Link>
                        )}
                    </div>
                    {/* A site that refuses embedding leaves the frame transparent, so this note shows through. */}
                    <div className="relative" style={{ height: panel.height }}>
                        <p className="absolute inset-0 flex items-center justify-center rounded-lg border border-dashed border-line p-4 text-center text-xs text-fg-subtle">
                            Still empty? This site may not allow embedding. Use the link above to open it.
                        </p>
                        <iframe
                            src={panel.url}
                            title={panel.title}
                            className="relative h-full w-full rounded-lg border-0"
                            sandbox="allow-scripts allow-same-origin"
                        />
                    </div>
                </div>
            ))}
            {editing && (
                <Form
                    action="/panels"
                    method="post"
                    resetOnSuccess
                    options={{ preserveScroll: true }}
                    className="grid gap-2 sm:grid-cols-[1fr_2fr_8rem_auto]"
                >
                    {({ errors, processing }) => (
                        <>
                            <input name="title" className="input" placeholder="Panel title" aria-label="Panel title" />
                            <input name="url" className="input" placeholder="Embed URL" aria-label="Embed URL" />
                            <input
                                name="height"
                                type="number"
                                className="input"
                                placeholder="Height px"
                                aria-label="Height"
                            />
                            <button className="btn" disabled={processing}>
                                Add panel
                            </button>
                            {(errors.title || errors.url || errors.height) && (
                                <p className="error sm:col-span-4">{errors.title ?? errors.url ?? errors.height}</p>
                            )}
                        </>
                    )}
                </Form>
            )}
        </div>
    );
}

export interface Overview {
    projects: number;
    services: number;
    running: number;
    failed: number;
}

export interface RecentDeployment {
    id: number;
    action: string;
    status: string;
    created_at: string;
    service: { uuid: string; name: string };
}

/** Hub data stays out of the startpage until the session is unlocked. */
function Locked({ what }: { what: string }) {
    return (
        <p className="flex items-center gap-2 text-sm text-fg-subtle">
            <Icon name="lock" size={14} />
            <span>
                <Link href="/unlock" className="text-accent-ink hover:underline">
                    Unlock
                </Link>{' '}
                to see {what}.
            </span>
        </p>
    );
}

export function OverviewWidget({ overview }: { overview: Overview | null }) {
    if (!overview) return <Locked what="projects and services" />;

    const tiles = [
        { label: 'Projects', value: overview.projects, href: '/projects', tone: '' },
        { label: 'Services', value: overview.services, href: '/projects', tone: '' },
        { label: 'Running', value: overview.running, href: '/containers', tone: 'text-success' },
        { label: 'Failed', value: overview.failed, href: '/projects', tone: overview.failed > 0 ? 'text-danger' : '' },
    ];

    return (
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
            {tiles.map((tile) => (
                <Link
                    key={tile.label}
                    href={tile.href}
                    className="rounded-lg border border-line bg-bg/40 px-3 py-2 hover:border-accent-ink/50 hover:bg-surface-2"
                >
                    <span className={`block text-2xl font-semibold tabular-nums ${tile.tone}`}>{tile.value}</span>
                    <span className="text-xs text-fg-subtle">{tile.label}</span>
                </Link>
            ))}
        </div>
    );
}

export function DeploymentsWidget({ deployments }: { deployments: RecentDeployment[] | null }) {
    if (!deployments) return <Locked what="recent deployments" />;
    if (deployments.length === 0) return <p className="text-sm text-fg-subtle">Nothing deployed yet.</p>;

    return (
        <ul className="divide-y divide-line">
            {deployments.map((deployment) => (
                <li key={deployment.id} className="flex min-w-0 items-center gap-3 py-2 text-sm">
                    <StatusDot status={deployment.status} />
                    <Link
                        href={`/services/${deployment.service.uuid}?tab=deployments`}
                        className="min-w-0 truncate hover:text-accent-ink"
                        title={deployment.service.name}
                    >
                        {deployment.service.name}
                    </Link>
                    <span className="hidden text-fg-subtle sm:inline">{statusLabel(deployment.action)}</span>
                    <Time value={deployment.created_at} className="ml-auto shrink-0 text-xs text-fg-subtle" />
                </li>
            ))}
        </ul>
    );
}
