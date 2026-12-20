import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import { ServerStatus } from '@/components/StatusDot';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import type { Server } from '@/types';
import Pagination, { usePagination } from '@/components/ui/Pagination';

export default function ServersIndex({
    servers,
    localUser,
    localAddress,
}: {
    servers: Server[];
    localUser: string | null;
    localAddress: string;
}) {
    const [syncing, setSyncing] = useState(false);
    const gateway = servers.find((server) => server.wg_gateway);
    const thisMachine = servers.find((server) => server.local);
    const page = usePagination(servers, 'servers');

    return (
        <AppLayout title="Servers">
            <PageHeader
                icon="servers"
                title="Servers"
                description="Machines the hub deploys to. Each one joins the hub's WireGuard network and keeps its address there for life."
            />
            <div className="grid gap-6 xl:grid-cols-[2fr_1fr]">
                <div className="space-y-2">
                    <div className="card flex flex-wrap items-center gap-3 text-sm">
                        <span className="font-medium">WireGuard network</span>
                        <span className="text-fg-subtle">
                            {gateway
                                ? `gateway: ${gateway.name} (${gateway.wg_endpoint ?? gateway.host})`
                                : 'no gateway yet: open a server and make the one with an open UDP port the gateway'}
                        </span>
                        {gateway && (
                            <button
                                className="btn-ghost ml-auto"
                                disabled={syncing}
                                onClick={() =>
                                    router.post(
                                        '/network/syncs',
                                        {},
                                        { onStart: () => setSyncing(true), onFinish: () => setSyncing(false) },
                                    )
                                }
                            >
                                {syncing ? 'Syncing…' : 'Sync network'}
                            </button>
                        )}
                    </div>

                    {servers.length === 0 && <p className="text-sm text-fg-subtle">No remote servers yet.</p>}
                    {page.items.map((server) => (
                        <div
                            key={server.uuid}
                            className="card flex min-w-0 flex-wrap items-center gap-3 hover:border-accent-ink/50"
                        >
                            <Link
                                href={`/servers/${server.uuid}`}
                                className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1"
                            >
                                <span className="min-w-0 font-medium break-words">{server.name}</span>
                                <span className="font-mono text-sm text-accent-ink">{server.wg_address}</span>
                                <span className="min-w-0 text-sm break-all text-fg-subtle">
                                    {server.username}@{server.host}:{server.port}
                                </span>
                                {server.runtime === 'docker' && (
                                    <span className="rounded border border-line-strong px-1.5 text-xs text-fg">
                                        Docker
                                    </span>
                                )}
                                {server.local && (
                                    <span className="rounded border border-line-strong px-1.5 text-xs text-fg">
                                        this machine
                                    </span>
                                )}
                                {server.wg_gateway && (
                                    <span className="rounded border border-accent-ink/50 px-1.5 text-xs text-accent-ink">
                                        gateway
                                    </span>
                                )}
                                <span className="ml-auto">
                                    <ServerStatus status={server.status} />
                                </span>
                            </Link>
                            <Link href={`/servers/${server.uuid}/terminal`} className="btn-ghost text-xs">
                                Terminal
                            </Link>
                        </div>
                    ))}
                    <Pagination state={page} label="Servers" />
                </div>

                <div className="space-y-6">
                    {!thisMachine && (
                        <Form action="/servers/local" method="post" className="card space-y-3">
                            {({ errors, processing }) => (
                                <>
                                    <h2 className="font-medium">Add this machine</h2>
                                    <p className="text-xs text-fg-subtle">
                                        The machine the hub runs on joins the WireGuard network like any server, so its
                                        services can get domains and its databases and Garage are reachable from other
                                        servers. The hub reaches it over SSH at <code>{localAddress}</code>; services
                                        you deploy &quot;locally&quot; keep running here as before.
                                    </p>
                                    <Field
                                        label="Your user on this machine"
                                        name="username"
                                        defaultValue={localUser ?? ''}
                                        placeholder="the account that runs Podman"
                                        error={errors.username}
                                    />
                                    <button className="btn w-full" disabled={processing}>
                                        Add this machine
                                    </button>
                                </>
                            )}
                        </Form>
                    )}

                    <Form action="/servers" method="post" className="card space-y-3">
                        {({ errors, processing }) => (
                            <>
                                <h2 className="font-medium">Add a server</h2>
                                <p className="text-xs text-fg-subtle">
                                    The hub reaches a server over SSH as a non-root user at its real address, LAN or
                                    public. Every server also joins the hub&apos;s WireGuard network and gets a
                                    permanent 10.213.7.x address; apps use that one, so a new real IP is a one-field
                                    change here.
                                </p>
                                <Field label="Name" name="name" placeholder="nas" maxLength={100} error={errors.name} />
                                <Field
                                    label="Real address"
                                    name="host"
                                    placeholder="192.168.1.20 or 203.0.113.9"
                                    error={errors.host}
                                />
                                <div className="grid grid-cols-2 gap-2">
                                    <Field
                                        label="SSH user"
                                        name="username"
                                        placeholder="rizzy"
                                        error={errors.username}
                                    />
                                    <Field
                                        label="Port"
                                        name="port"
                                        type="number"
                                        placeholder="22"
                                        error={errors.port}
                                    />
                                </div>
                                <label className="block">
                                    <span className="label">Container runtime</span>
                                    <select name="runtime" className="input" defaultValue="podman">
                                        <option value="podman">Podman (rootless)</option>
                                        <option value="docker">Docker</option>
                                    </select>
                                    {errors.runtime && <p className="error">{errors.runtime}</p>}
                                </label>
                                <p className="text-xs text-fg-subtle">
                                    Podman runs everything as the SSH user, without root. With Docker that user controls
                                    the whole machine. Docker servers host your projects; the proxy and one-click S3 run
                                    on Podman servers, and image builds aren&apos;t available on Docker yet.
                                </p>
                                <button className="btn w-full" disabled={processing}>
                                    Add and create keys
                                </button>
                            </>
                        )}
                    </Form>
                </div>
            </div>
        </AppLayout>
    );
}
