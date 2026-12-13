import { Form, Link } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import AppLayout from '@/layouts/AppLayout';
import type { Service } from '@/types';

interface Bookmark {
    uuid: string;
    title: string;
    url: string;
    category: string;
}

interface Panel {
    uuid: string;
    title: string;
    url: string;
    height: number;
}

interface HostStats {
    hostname: string;
    uptime_secs: number;
    load: [number, number, number];
    cpus: number;
    memory_total_bytes: number;
    memory_available_bytes: number;
    disk_total_bytes: number;
    disk_available_bytes: number;
}

interface ServerRow {
    uuid: string;
    name: string;
    host: string;
    status: string;
}

interface Props {
    bookmarks: Bookmark[];
    panels: Panel[];
    servers: ServerRow[];
    services: Service[];
    servicesError: string | null;
    host: HostStats;
    searchUrl: string;
}

const gib = (bytes: number) => `${(bytes / 1024 ** 3).toFixed(1)} GiB`;

function uptime(seconds: number): string {
    const days = Math.floor(seconds / 86400);
    const hours = Math.floor((seconds % 86400) / 3600);
    return days > 0 ? `${days}d ${hours}h` : `${hours}h ${Math.floor((seconds % 3600) / 60)}m`;
}

function Meter({ label, used, total }: { label: string; used: number; total: number }) {
    const percent = total > 0 ? Math.round((used / total) * 100) : 0;

    return (
        <div>
            <div className="flex justify-between text-xs text-zinc-400">
                <span>{label}</span>
                <span>
                    {gib(used)} / {gib(total)}
                </span>
            </div>
            <div className="mt-1 h-1.5 rounded-full bg-zinc-800">
                <div
                    className={`h-1.5 rounded-full ${percent > 85 ? 'bg-red-500' : 'bg-emerald-500'}`}
                    style={{ width: `${percent}%` }}
                />
            </div>
        </div>
    );
}

function groupBy<T>(items: T[], key: (item: T) => string): [string, T[]][] {
    const groups = new Map<string, T[]>();
    for (const item of items) {
        groups.set(key(item), [...(groups.get(key(item)) ?? []), item]);
    }
    return [...groups.entries()];
}

export default function Home({ bookmarks, panels, servers, services, servicesError, host, searchUrl }: Props) {
    const [editing, setEditing] = useState(false);
    const bookmarkGroups = useMemo(() => groupBy(bookmarks, (b) => b.category), [bookmarks]);
    const serviceGroups = useMemo(() => groupBy(services, (s) => s.group), [services]);

    function search(event: React.FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const value = new FormData(event.currentTarget).get('q');
        const query = typeof value === 'string' ? value.trim() : '';
        if (query) {
            window.location.href = searchUrl.replace('{query}', encodeURIComponent(query));
        }
    }

    return (
        <AppLayout title="Start">
            <form onSubmit={search} className="mx-auto max-w-2xl pt-6">
                <input
                    name="q"
                    className="input py-3 text-base"
                    placeholder="Search the web…"
                    autoFocus
                    autoComplete="off"
                />
            </form>

            {serviceGroups.length > 0 && (
                <section className="space-y-3">
                    {serviceGroups.map(([group, items]) => (
                        <div key={group}>
                            <h2 className="label">{group}</h2>
                            <div className="grid grid-cols-2 gap-2 sm:grid-cols-3 lg:grid-cols-5">
                                {items.map((service) => (
                                    <a
                                        key={service.url}
                                        href={service.url}
                                        className="card flex items-center gap-2 hover:border-emerald-700"
                                    >
                                        <span
                                            className={`h-2 w-2 rounded-full ${service.running ? 'bg-emerald-500' : 'bg-zinc-600'}`}
                                        />
                                        <span className="truncate">{service.name}</span>
                                    </a>
                                ))}
                            </div>
                        </div>
                    ))}
                </section>
            )}

            <section className="space-y-3">
                <div className="flex items-center justify-between">
                    <h2 className="label">Bookmarks</h2>
                    <button className="text-xs text-zinc-500 hover:text-white" onClick={() => setEditing(!editing)}>
                        {editing ? 'Done' : 'Edit'}
                    </button>
                </div>
                {bookmarkGroups.length === 0 && !editing && (
                    <p className="text-sm text-zinc-500">No bookmarks yet. Click Edit to add some.</p>
                )}
                <div className="grid gap-4 md:grid-cols-3">
                    {bookmarkGroups.map(([category, items]) => (
                        <div key={category} className="card space-y-1">
                            <div className="text-sm font-medium text-zinc-300">{category}</div>
                            {items.map((bookmark) => (
                                <div key={bookmark.uuid} className="flex items-center gap-2">
                                    <a
                                        href={bookmark.url}
                                        className="truncate text-sm text-emerald-300 hover:underline"
                                    >
                                        {bookmark.title}
                                    </a>
                                    {editing && (
                                        <Link
                                            href={`/bookmarks/${bookmark.uuid}`}
                                            method="delete"
                                            as="button"
                                            className="ml-auto text-xs text-red-400"
                                        >
                                            remove
                                        </Link>
                                    )}
                                </div>
                            ))}
                        </div>
                    ))}
                </div>
                {editing && (
                    <Form
                        action="/bookmarks"
                        method="post"
                        resetOnSuccess
                        className="card grid gap-2 md:grid-cols-[1fr_2fr_1fr_auto]"
                    >
                        {({ errors, processing }) => (
                            <>
                                <input name="title" className="input" placeholder="Title" />
                                <input name="url" className="input" placeholder="https://…" />
                                <input name="category" className="input" placeholder="Group (General)" />
                                <button className="btn" disabled={processing}>
                                    Add
                                </button>
                                {(errors.title || errors.url) && (
                                    <p className="error md:col-span-4">{errors.title ?? errors.url}</p>
                                )}
                            </>
                        )}
                    </Form>
                )}
            </section>

            <section className="grid gap-4 md:grid-cols-3">
                <div className="card space-y-3">
                    <div className="flex items-baseline justify-between">
                        <h2 className="label">This machine</h2>
                        <span className="text-xs text-zinc-500">{host.hostname}</span>
                    </div>
                    <div className="grid grid-cols-3 gap-2 text-center">
                        {host.load.map((value, index) => (
                            <div key={index}>
                                <div className="text-lg font-semibold">{value.toFixed(2)}</div>
                                <div className="text-xs text-zinc-500">load {[1, 5, 15][index]}m</div>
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
                    <div className="text-xs text-zinc-500">
                        {host.cpus} CPUs · up {uptime(host.uptime_secs)}
                    </div>
                </div>

                <div className="card space-y-2 md:col-span-2">
                    <h2 className="label">Servers</h2>
                    {servers.length === 0 && (
                        <p className="text-sm text-zinc-500">No remote servers yet. Add them under Servers.</p>
                    )}
                    {servers.map((server) => (
                        <div key={server.uuid} className="flex items-center gap-3 text-sm">
                            <span
                                className={`h-2 w-2 rounded-full ${
                                    server.status === 'ready'
                                        ? 'bg-emerald-500'
                                        : server.status === 'unreachable'
                                          ? 'bg-red-500'
                                          : 'bg-amber-500'
                                }`}
                            />
                            <span>{server.name}</span>
                            <span className="text-zinc-500">{server.host}</span>
                            <span className="ml-auto text-xs text-zinc-500">{server.status}</span>
                        </div>
                    ))}
                    {servicesError && <p className="text-xs text-amber-400">Local Podman: {servicesError}</p>}
                </div>
            </section>

            <section className="space-y-3">
                {panels.map((panel) => (
                    <div key={panel.uuid} className="card space-y-2">
                        <div className="flex items-center justify-between">
                            <h2 className="label">{panel.title}</h2>
                            {editing && (
                                <Link
                                    href={`/panels/${panel.uuid}`}
                                    method="delete"
                                    as="button"
                                    className="text-xs text-red-400"
                                >
                                    remove
                                </Link>
                            )}
                        </div>
                        <iframe
                            src={panel.url}
                            title={panel.title}
                            className="w-full rounded-lg border-0 bg-zinc-950"
                            style={{ height: panel.height }}
                            sandbox="allow-scripts allow-same-origin"
                        />
                    </div>
                ))}
                {editing && (
                    <Form
                        action="/panels"
                        method="post"
                        resetOnSuccess
                        className="card grid gap-2 md:grid-cols-[1fr_2fr_8rem_auto]"
                    >
                        {({ errors, processing }) => (
                            <>
                                <input name="title" className="input" placeholder="Panel title" />
                                <input name="url" className="input" placeholder="Grafana panel embed URL" />
                                <input name="height" type="number" className="input" placeholder="Height px" />
                                <button className="btn" disabled={processing}>
                                    Add panel
                                </button>
                                {(errors.title || errors.url || errors.height) && (
                                    <p className="error md:col-span-4">{errors.title ?? errors.url ?? errors.height}</p>
                                )}
                            </>
                        )}
                    </Form>
                )}
            </section>
        </AppLayout>
    );
}
