import { Link, router } from '@inertiajs/react';

import { statusLabel } from '@/components/StatusDot';
import Badge from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import PageHeader from '@/components/ui/PageHeader';
import Reason from '@/components/ui/Reason';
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
    running: 'text-success',
    deploying: 'text-warning',
    failed: 'text-danger',
};

const notInNetwork = 'Connect this server to WireGuard on its server page first.';

function openBlocked(instance: Instance): string | null {
    if (instance.service.status !== 'running') {
        return instance.service.status === 'deploying'
            ? 'Opens once the deployment finishes.'
            : 'Not running. Deploy it from its service page.';
    }

    return instance.address ? null : 'No web address yet. Add a domain on its service page.';
}

export default function Ai({ servers }: Props) {
    const installed = servers.filter((row) => row.instance).length;

    return (
        <AppLayout title="AI">
            <PageHeader
                icon="ai"
                title="T3 Code"
                description={`On ${installed} of ${servers.length} servers`}
                actions={
                    installed > 1 && (
                        <Button
                            variant="ghost"
                            onClick={() => router.post('/ai/pairings', {}, { preserveScroll: true })}
                        >
                            Link instances now
                        </Button>
                    )
                }
            />

            {servers.length === 0 && (
                <div className="card text-sm text-fg-muted">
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
                                    <span className="ml-2">
                                        <Badge tone="accent">main</Badge>
                                    </span>
                                )}
                            </div>
                            <div className="text-xs text-fg-subtle">{server.wg_address ?? 'not in WireGuard'}</div>
                        </div>

                        {instance ? (
                            <>
                                <div className="min-w-0 flex-1">
                                    <div className={STATE[instance.service.status] ?? 'text-fg-muted'}>
                                        {statusLabel(instance.service.status)}
                                        {instance.address && (
                                            <span className="ml-2 text-xs text-fg-subtle">{instance.address}</span>
                                        )}
                                    </div>
                                    {instance.pairing && (
                                        <div className="truncate text-xs text-fg-subtle" title={instance.pairing}>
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
                                    <Button
                                        reason={openBlocked(instance)}
                                        onClick={() => router.post(`/ai/servers/${server.uuid}/sign-in`)}
                                    >
                                        Open
                                    </Button>
                                </div>
                                <div className="basis-full">
                                    <Reason>{openBlocked(instance)}</Reason>
                                </div>
                            </>
                        ) : (
                            <>
                                <div className="flex-1 text-fg-subtle">Not installed</div>
                                <Button
                                    reason={server.wg_address ? null : notInNetwork}
                                    onClick={() =>
                                        router.post(`/ai/servers/${server.uuid}/instance`, {}, { preserveScroll: true })
                                    }
                                >
                                    Install
                                </Button>
                                {!server.wg_address && (
                                    <div className="basis-full">
                                        <Reason>{notInNetwork}</Reason>
                                    </div>
                                )}
                            </>
                        )}
                    </div>
                ))}
            </div>

            <div className="card max-w-3xl space-y-2 text-sm text-fg-muted">
                <p>
                    Each server runs T3 Code in its own Podman container, with Claude Code and Codex inside. You sign in
                    to Claude or ChatGPT there with your own account; the hub never sees those tokens.
                </p>
                <p>
                    The main instance is linked to every other one with T3 Code&apos;s linked environments, so its
                    agents can start and delegate work on the other servers. Links go over HTTPS on each instance&apos;s{' '}
                    <code>.internal</code> name, so a proxy has to be set up on the{' '}
                    <Link href="/proxies" className="underline">
                        Proxy page
                    </Link>
                    .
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
