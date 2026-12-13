import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import AppLayout from '@/layouts/AppLayout';
import type { Server } from '@/types';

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

    return (
        <AppLayout title="Servers">
            <div className="grid gap-6 md:grid-cols-[2fr_1fr]">
                <div className="space-y-2">
                    <div className="card flex flex-wrap items-center gap-3 text-sm">
                        <span className="font-medium">WireGuard network</span>
                        <span className="text-zinc-500">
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

                    {servers.length === 0 && <p className="text-sm text-zinc-500">No remote servers yet.</p>}
                    {servers.map((server) => (
                        <div key={server.uuid} className="card flex items-center gap-3 hover:border-emerald-700">
                            <Link href={`/servers/${server.uuid}`} className="flex flex-1 items-center gap-3">
                                <span
                                    className={`h-2 w-2 rounded-full ${
                                        server.status === 'ready'
                                            ? 'bg-emerald-500'
                                            : server.status === 'unreachable'
                                              ? 'bg-red-500'
                                              : 'bg-amber-500'
                                    }`}
                                />
                                <span className="font-medium">{server.name}</span>
                                <span className="font-mono text-sm text-emerald-300">{server.wg_address}</span>
                                <span className="text-sm text-zinc-500">
                                    {server.username}@{server.host}:{server.port}
                                </span>
                                {server.local && (
                                    <span className="rounded border border-zinc-700 px-1.5 text-xs text-zinc-300">
                                        this machine
                                    </span>
                                )}
                                {server.wg_gateway && (
                                    <span className="rounded border border-emerald-800 px-1.5 text-xs text-emerald-300">
                                        gateway
                                    </span>
                                )}
                                <span className="ml-auto text-xs text-zinc-500">{server.status}</span>
                            </Link>
                            <Link href={`/servers/${server.uuid}/terminal`} className="btn-ghost text-xs">
                                Terminal
                            </Link>
                        </div>
                    ))}
                </div>

                <div className="space-y-6">
                    {!thisMachine && (
                        <Form action="/servers/local" method="post" className="card space-y-3">
                            {({ errors, processing }) => (
                                <>
                                    <h2 className="font-medium">Add this machine</h2>
                                    <p className="text-xs text-zinc-500">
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
                                <p className="text-xs text-zinc-500">
                                    The hub reaches a server over SSH as a non-root user at its real address, LAN or
                                    public. Every server also joins the hub&apos;s WireGuard network and gets a
                                    permanent 10.213.7.x address; apps use that one, so a new real IP is a one-field
                                    change here.
                                </p>
                                <Field label="Name" name="name" placeholder="nas" error={errors.name} />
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
                                        placeholder="podman"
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
