import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import CheckList, { needsSetup } from '@/components/servers/CheckList';
import HealthCard from '@/components/servers/HealthCard';
import HostedList from '@/components/servers/HostedList';
import { runtimeLabel } from '@/components/servers/ServerList';
import type { ServerTask } from '@/components/servers/SetupTab';
import Button from '@/components/ui/Button';
import Status from '@/components/ui/Status';
import type { Preflight, Server } from '@/types';
import type { Figures, Look } from '@/types/health';
import type { Gateway, HostedRow } from '@/types/inventories';

export interface ServerProxy {
    uuid: string;
    status: string;
}

export default function OverviewTab({
    server,
    preflight,
    gateway,
    proxy,
    hosted,
    looks,
    running,
    onRun,
    onEdit,
    wireguard,
}: {
    server: Server & Figures;
    preflight: Preflight | null;
    gateway: Gateway | null;
    proxy: ServerProxy | null;
    hosted: HostedRow[];
    looks: Look[] | undefined;
    running: ServerTask | null;
    onRun: (task: ServerTask) => void;
    onEdit: () => void;
    /** Once setup is done and hidden, the network is looked after here. */
    wireguard: ReactNode;
}) {
    return (
        <>
            <section className="card space-y-3">
                <div className="flex flex-wrap items-center gap-3">
                    <h2 className="text-base font-medium">Connection</h2>
                    <Button type="button" variant="ghost" className="ml-auto" onClick={onEdit}>
                        Edit connection
                    </Button>
                </div>
                <dl className="tap-links grid gap-x-6 gap-y-3 text-sm sm:grid-cols-2 lg:grid-cols-3">
                    <Fact label="SSH address">
                        <span className="font-mono">
                            {server.username}@{server.host}:{server.port}
                        </span>
                    </Fact>
                    <Fact label="WireGuard address">
                        <span className="font-mono">{server.wg_address ?? 'Not set'}</span>
                    </Fact>
                    <Fact label="Gateway">
                        {server.wg_gateway ? (
                            `This server, at ${gateway?.endpoint ?? server.host}`
                        ) : gateway ? (
                            <Link href={`/servers/${gateway.uuid}`} className="hover:underline">
                                {gateway.name}
                            </Link>
                        ) : (
                            'None chosen'
                        )}
                    </Fact>
                    <Fact label="Runtime">{runtimeLabel[server.runtime]}</Fact>
                    <Fact label="Reverse proxy">
                        {proxy ? (
                            <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
                                <Status value={proxy.status} />
                                <Link href="/proxies" className="text-accent-ink hover:underline">
                                    Manage
                                </Link>
                            </span>
                        ) : (
                            'None'
                        )}
                    </Fact>
                </dl>
            </section>
            {server.status !== 'new' && (
                <HealthCard figures={server} looks={looks} told={server.status === 'unreachable'} />
            )}
            <HostedList hosted={hosted} />
            {preflight && (
                <section className="card space-y-3">
                    <div className="flex flex-wrap items-center gap-3">
                        <h2 className="text-base font-medium">
                            {server.status === 'unreachable' ? 'Last check that reached it' : 'Last check'}
                        </h2>
                        {/* A warning doesn't keep a server from being ready, and the steps are hidden by then. */}
                        {needsSetup(preflight) && (
                            <Button
                                type="button"
                                variant="ghost"
                                className="ml-auto"
                                disabled={running !== null}
                                onClick={() => onRun('setups')}
                            >
                                {running === 'setups' ? 'Setting up…' : 'Set up'}
                            </Button>
                        )}
                    </div>
                    <CheckList preflight={preflight} server={server} />
                </section>
            )}
            {wireguard}
        </>
    );
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
    return (
        <div className="min-w-0 space-y-0.5">
            <dt className="text-xs text-fg-muted">{label}</dt>
            <dd className="wrap-anywhere">{children}</dd>
        </div>
    );
}
