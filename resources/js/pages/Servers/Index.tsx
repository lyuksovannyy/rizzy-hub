import { Form, Link } from '@inertiajs/react';

import Field from '@/components/Field';
import AppLayout from '@/layouts/AppLayout';
import type { Server } from '@/types';

export default function ServersIndex({ servers }: { servers: Server[] }) {
    return (
        <AppLayout title="Servers">
            <div className="grid gap-6 md:grid-cols-[2fr_1fr]">
                <div className="space-y-2">
                    {servers.length === 0 && <p className="text-sm text-zinc-500">No remote servers yet.</p>}
                    {servers.map((server) => (
                        <Link
                            key={server.id}
                            href={`/servers/${server.id}`}
                            className="card flex items-center gap-3 hover:border-emerald-700"
                        >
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
                            <span className="text-sm text-zinc-500">
                                {server.username}@{server.host}:{server.port}
                            </span>
                            <span className="ml-auto text-xs text-zinc-500">{server.status}</span>
                        </Link>
                    ))}
                </div>

                <Form action="/servers" method="post" className="card space-y-3">
                    {({ errors, processing }) => (
                        <>
                            <h2 className="font-medium">Add a server</h2>
                            <p className="text-xs text-zinc-500">
                                One method for every server: SSH as a non-root user that runs rootless Podman. Use a LAN
                                address, a Tailscale name or a WireGuard IP; the hub doesn&apos;t care which network it
                                is.
                            </p>
                            <Field label="Name" name="name" placeholder="nas" error={errors.name} />
                            <Field
                                label="Host"
                                name="host"
                                placeholder="192.168.1.20 or vps.tailnet.ts.net"
                                error={errors.host}
                            />
                            <div className="grid grid-cols-2 gap-2">
                                <Field label="SSH user" name="username" placeholder="podman" error={errors.username} />
                                <Field label="Port" name="port" type="number" placeholder="22" error={errors.port} />
                            </div>
                            <button className="btn w-full" disabled={processing}>
                                Add and create key
                            </button>
                        </>
                    )}
                </Form>
            </div>
        </AppLayout>
    );
}
