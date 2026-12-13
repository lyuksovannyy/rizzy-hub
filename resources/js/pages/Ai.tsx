import { Link, router } from '@inertiajs/react';

import AppLayout from '@/layouts/AppLayout';
import type { ProjectService, Server } from '@/types';

interface Instance {
    main: boolean;
    pairing: string | null;
    paired_at: string | null;
    service: ProjectService;
    address: string | null;
}

interface Row {
    server: Server;
    instance: Instance | null;
}

interface Props {
    servers: Row[];
}

const STATE: Record<string, string> = {
    running: 'text-emerald-400',
    deploying: 'text-amber-300',
    failed: 'text-red-400',
};

export default function Ai({ servers }: Props) {
    const installed = servers.filter((row) => row.instance).length;

    return (
        <AppLayout title="AI" wide>
            <div className="flex flex-wrap items-center gap-3">
                <h1 className="font-semibold">T3 Code</h1>
                <span className="text-xs text-zinc-500">
                    on {installed} of {servers.length} servers
                </span>
                {installed > 1 && (
                    <button
                        className="btn-ghost ml-auto"
                        onClick={() => router.post('/ai/pairings', {}, { preserveScroll: true })}
                    >
                        Link instances now
                    </button>
                )}
            </div>

            {servers.length === 0 && (
                <div className="card text-sm text-zinc-400">
                    No servers yet. Add one on the{' '}
                    <Link href="/servers" className="underline">
                        Servers page
                    </Link>
                    , including this machine if T3 Code should run here.
                </div>
            )}

            <div className="space-y-2">
                {servers.map(({ server, instance }) => (
                    <div key={server.uuid} className="card flex flex-wrap items-center gap-3 text-sm">
                        <div className="min-w-48">
                            <div className="font-medium">
                                {server.name}
                                {instance?.main && (
                                    <span className="ml-2 rounded bg-indigo-500/20 px-1.5 py-0.5 text-xs text-indigo-300">
                                        main
                                    </span>
                                )}
                            </div>
                            <div className="text-xs text-zinc-500">{server.wg_address ?? 'not in WireGuard'}</div>
                        </div>

                        {instance ? (
                            <>
                                <div className="min-w-0 flex-1">
                                    <div className={STATE[instance.service.status] ?? 'text-zinc-400'}>
                                        {instance.service.status}
                                        {instance.address && (
                                            <span className="ml-2 text-xs text-zinc-500">{instance.address}</span>
                                        )}
                                    </div>
                                    {instance.pairing && (
                                        <div className="truncate text-xs text-zinc-500" title={instance.pairing}>
                                            {instance.pairing}
                                        </div>
                                    )}
                                </div>
                                <div className="flex gap-2">
                                    <Link href={`/services/${instance.service.uuid}`} className="btn-ghost">
                                        Service
                                    </Link>
                                    {!instance.main && (
                                        <button
                                            className="btn-ghost"
                                            onClick={() =>
                                                router.put(
                                                    `/ai/servers/${server.uuid}/main`,
                                                    {},
                                                    { preserveScroll: true },
                                                )
                                            }
                                        >
                                            Make main
                                        </button>
                                    )}
                                    <button
                                        className="btn"
                                        disabled={instance.service.status !== 'running' || !instance.address}
                                        onClick={() => router.post(`/ai/servers/${server.uuid}/sign-in`)}
                                    >
                                        Open
                                    </button>
                                </div>
                            </>
                        ) : (
                            <>
                                <div className="flex-1 text-zinc-500">not installed</div>
                                <button
                                    className="btn"
                                    disabled={!server.wg_address}
                                    onClick={() =>
                                        router.post(`/ai/servers/${server.uuid}/instance`, {}, { preserveScroll: true })
                                    }
                                >
                                    Install
                                </button>
                            </>
                        )}
                    </div>
                ))}
            </div>

            <div className="card max-w-3xl space-y-2 text-sm text-zinc-400">
                <p>
                    Each server runs T3 Code in its own Podman container, with Claude Code and Codex inside. You sign in
                    to Claude or ChatGPT there with your own account; the hub never sees those tokens.
                </p>
                <p>
                    The main instance is linked to every other one with T3 Code&apos;s linked environments, so its
                    agents can start and delegate work on the other servers. Links go over HTTPS on each instance&apos;s{' '}
                    <code>.internal</code> name, so a proxy has to be set up on the Servers page.
                </p>
                <p>
                    Open signs this browser in with a one-time pairing link. A <code>.internal</code> address only opens
                    from a device in the WireGuard network that trusts the hub&apos;s certificate authority; add a
                    public or LAN domain to the service to open it from elsewhere.
                </p>
            </div>
        </AppLayout>
    );
}
