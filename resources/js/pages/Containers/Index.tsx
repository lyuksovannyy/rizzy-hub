import { Link, router } from '@inertiajs/react';

import AppLayout from '@/layouts/AppLayout';
import type { Container } from '@/types';

interface Props {
    server: string;
    servers: { id: string; name: string }[];
    containers: Container[];
    error: string | null;
}

function act(server: string, name: string, action: string) {
    if (action === 'remove' && !window.confirm(`Remove ${name}? Its data in anonymous volumes is lost.`)) {
        return;
    }
    if ((action === 'stop' || action === 'restart') && !window.confirm(`${action} ${name}?`)) {
        return;
    }
    router.post(`/containers/${server}/${encodeURIComponent(name)}/actions`, { action }, { preserveScroll: true });
}

export default function ContainersIndex({ server, servers, containers, error }: Props) {
    const targets = [{ id: 'local', name: 'This machine' }, ...servers];

    return (
        <AppLayout title="Containers">
            <div className="flex flex-wrap items-center gap-2">
                {targets.map((target) => (
                    <Link
                        key={target.id}
                        href={`/containers?server=${target.id}`}
                        className={target.id === server ? 'btn' : 'btn-ghost'}
                    >
                        {target.name}
                    </Link>
                ))}
            </div>

            {error && <div className="card border-red-900 text-sm text-red-300">{error}</div>}

            <div className="overflow-x-auto rounded-xl border border-zinc-800">
                <table className="w-full text-sm">
                    <thead className="bg-zinc-900 text-left text-xs text-zinc-400 uppercase">
                        <tr>
                            <th className="px-3 py-2">Name</th>
                            <th className="px-3 py-2">Image</th>
                            <th className="px-3 py-2">Status</th>
                            <th className="px-3 py-2">Ports</th>
                            <th className="px-3 py-2" />
                        </tr>
                    </thead>
                    <tbody>
                        {containers.length === 0 && !error && (
                            <tr>
                                <td colSpan={5} className="px-3 py-6 text-center text-zinc-500">
                                    No containers on this machine.
                                </td>
                            </tr>
                        )}
                        {containers.map((container) => (
                            <tr key={container.id} className="border-t border-zinc-800">
                                <td className="px-3 py-2 font-medium">
                                    <span
                                        className={`mr-2 inline-block h-2 w-2 rounded-full ${container.state === 'running' ? 'bg-emerald-500' : 'bg-zinc-600'}`}
                                    />
                                    {container.name}
                                </td>
                                <td className="max-w-xs truncate px-3 py-2 text-zinc-400">{container.image}</td>
                                <td className="px-3 py-2 text-zinc-400">{container.status}</td>
                                <td className="px-3 py-2 font-mono text-xs text-zinc-400">
                                    {container.ports.join(', ')}
                                </td>
                                <td className="px-3 py-2">
                                    <div className="flex justify-end gap-1">
                                        <Link
                                            href={`/containers/${server}/${encodeURIComponent(container.name)}/logs`}
                                            className="btn-ghost px-2 py-1 text-xs"
                                        >
                                            Logs
                                        </Link>
                                        {container.state === 'running' ? (
                                            <>
                                                <button
                                                    className="btn-ghost px-2 py-1 text-xs"
                                                    onClick={() => act(server, container.name, 'restart')}
                                                >
                                                    Restart
                                                </button>
                                                <button
                                                    className="btn-ghost px-2 py-1 text-xs"
                                                    onClick={() => act(server, container.name, 'stop')}
                                                >
                                                    Stop
                                                </button>
                                            </>
                                        ) : (
                                            <>
                                                <button
                                                    className="btn-ghost px-2 py-1 text-xs"
                                                    onClick={() => act(server, container.name, 'start')}
                                                >
                                                    Start
                                                </button>
                                                <button
                                                    className="btn-danger px-2 py-1 text-xs"
                                                    onClick={() => act(server, container.name, 'remove')}
                                                >
                                                    Remove
                                                </button>
                                            </>
                                        )}
                                    </div>
                                </td>
                            </tr>
                        ))}
                    </tbody>
                </table>
            </div>
            <p className="text-xs text-zinc-500">
                Containers with a <code>rizzy.url</code> (or Homepage&apos;s <code>homepage.href</code>) label show up
                on the startpage automatically.
            </p>
        </AppLayout>
    );
}
