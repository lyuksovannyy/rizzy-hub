import { Link, router } from '@inertiajs/react';

import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import type { Container } from '@/types';
import { confirm } from '@/lib/confirm';
import Pagination, { usePagination } from '@/components/ui/Pagination';

interface Props {
    server: string;
    servers: { id: string; name: string }[];
    containers: Container[];
    error: string | null;
}

const questions: Record<string, (name: string) => string> = {
    remove: (name) => `Remove ${name}? Its data in anonymous volumes is lost.`,
    stop: (name) => `Stop ${name}?`,
    restart: (name) => `Restart ${name}?`,
};

async function act(server: string, name: string, action: string) {
    const question = questions[action];
    if (question && !(await confirm(question(name), { action: action[0].toUpperCase() + action.slice(1) }))) {
        return;
    }
    router.post(`/containers/${server}/${encodeURIComponent(name)}/actions`, { action }, { preserveScroll: true });
}

function StateDot({ state }: { state: string }) {
    return (
        <span
            title={state}
            className={`mt-1.5 h-2 w-2 shrink-0 rounded-full ${state === 'running' ? 'bg-success' : 'bg-fg-subtle'}`}
        />
    );
}

function Actions({ server, container, wrap = true }: { server: string; container: Container; wrap?: boolean }) {
    const button = 'btn-ghost px-3 py-1.5 text-xs';

    return (
        <div className={`flex justify-end gap-1 ${wrap ? 'flex-wrap' : ''}`}>
            <Link href={`/containers/${server}/${encodeURIComponent(container.name)}/logs`} className={button}>
                Logs
            </Link>
            {container.state === 'running' ? (
                <>
                    <button className={button} onClick={() => act(server, container.name, 'restart')}>
                        Restart
                    </button>
                    <button className={button} onClick={() => act(server, container.name, 'stop')}>
                        Stop
                    </button>
                </>
            ) : (
                <>
                    <button className={button} onClick={() => act(server, container.name, 'start')}>
                        Start
                    </button>
                    <button
                        className="btn-danger px-3 py-1.5 text-xs"
                        onClick={() => act(server, container.name, 'remove')}
                    >
                        Remove
                    </button>
                </>
            )}
        </div>
    );
}

export default function ContainersIndex({ server, servers, containers, error }: Props) {
    const targets = [{ id: 'local', name: 'This machine' }, ...servers];
    const page = usePagination(containers, 'containers');

    return (
        <AppLayout title="Containers">
            <PageHeader
                icon="containers"
                title="Containers"
                description="Everything Podman or Docker runs on a machine, including containers the hub didn't start."
            />
            <nav aria-label="Machine" className="flex flex-wrap items-center gap-2">
                {targets.map((target) => (
                    <Link
                        key={target.id}
                        href={`/containers?server=${target.id}`}
                        title={target.name}
                        aria-current={target.id === server ? 'page' : undefined}
                        className={`max-w-full ${target.id === server ? 'btn' : 'btn-ghost'}`}
                    >
                        <span className="truncate">{target.name}</span>
                    </Link>
                ))}
            </nav>

            {error && <div className="card border-danger/40 text-sm text-danger">{error}</div>}

            {containers.length === 0 && !error && (
                <div className="card text-center text-sm text-fg-subtle">No containers on this machine.</div>
            )}

            {containers.length > 0 && (
                <>
                    <ul className="space-y-2 xl:hidden">
                        {page.items.map((container) => (
                            <li key={container.id} className="card space-y-2">
                                <div className="flex items-start gap-2">
                                    <StateDot state={container.state} />
                                    <span className="min-w-0 flex-1 font-medium break-words">{container.name}</span>
                                    <span className="text-xs whitespace-nowrap text-fg-muted">{container.status}</span>
                                </div>
                                <p className="text-sm break-all text-fg-muted">{container.image}</p>
                                {container.ports.length > 0 && (
                                    <p className="font-mono text-xs break-all text-fg-muted">
                                        {container.ports.join(', ')}
                                    </p>
                                )}
                                <Actions server={server} container={container} />
                            </li>
                        ))}
                    </ul>

                    <div className="hidden overflow-x-auto rounded-xl border border-line bg-surface xl:block">
                        <table className="w-full text-sm">
                            <thead className="bg-surface-2 text-left text-xs text-fg-muted uppercase">
                                <tr>
                                    <th className="px-3 py-2">Name</th>
                                    <th className="px-3 py-2">Image</th>
                                    <th className="px-3 py-2">Status</th>
                                    <th className="px-3 py-2">Ports</th>
                                    <th className="px-3 py-2">
                                        <span className="sr-only">Actions</span>
                                    </th>
                                </tr>
                            </thead>
                            <tbody>
                                {page.items.map((container) => (
                                    <tr key={container.id} className="border-t border-line align-top">
                                        <td className="min-w-48 px-3 py-2 font-medium">
                                            <span className="flex items-start gap-2">
                                                <StateDot state={container.state} />
                                                {container.name}
                                            </span>
                                        </td>
                                        <td className="max-w-xs min-w-40 px-3 py-2 break-all text-fg-muted">
                                            {container.image}
                                        </td>
                                        <td className="px-3 py-2 whitespace-nowrap text-fg-muted">
                                            {container.status}
                                        </td>
                                        <td className="px-3 py-2 font-mono text-xs text-fg-muted">
                                            {container.ports.map((port) => (
                                                <span key={port} className="block whitespace-nowrap">
                                                    {port}
                                                </span>
                                            ))}
                                        </td>
                                        <td className="px-3 py-2">
                                            <Actions server={server} container={container} wrap={false} />
                                        </td>
                                    </tr>
                                ))}
                            </tbody>
                        </table>
                    </div>
                    <Pagination state={page} label="Containers" />
                </>
            )}
            <p className="text-xs text-fg-subtle">
                Containers with a <code>rizzy.url</code> (or Homepage&apos;s <code>homepage.href</code>) label show up
                on Home automatically.
            </p>
        </AppLayout>
    );
}
