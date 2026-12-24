import { router } from '@inertiajs/react';
import { useState } from 'react';

import AddServerDialog from '@/components/servers/AddServerDialog';
import AddThisMachineDialog from '@/components/servers/AddThisMachineDialog';
import ServerList from '@/components/servers/ServerList';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import type { ServerRow } from '@/types/inventories';

export default function ServersIndex({
    servers,
    localUser,
    localAddress,
}: {
    servers: ServerRow[];
    localUser: string | null;
    localAddress: string;
}) {
    const [adding, setAdding] = useState<'server' | 'local' | null>(null);
    const [syncing, setSyncing] = useState(false);
    const gateway = servers.find((server) => server.wg_gateway);
    const add = (
        <>
            {!servers.some(({ local }) => local) && (
                <Button type="button" variant="ghost" onClick={() => setAdding('local')}>
                    Add this machine
                </Button>
            )}
            <Button type="button" icon="add" onClick={() => setAdding('server')}>
                Add server
            </Button>
        </>
    );
    const sync = () =>
        router.post(
            '/network/syncs',
            {},
            { preserveScroll: true, onStart: () => setSyncing(true), onFinish: () => setSyncing(false) },
        );

    return (
        <AppLayout title="Servers">
            <PageHeader
                icon="servers"
                title="Servers"
                description="Machines the hub deploys to. Each one joins the hub's WireGuard network and keeps its address there for life."
                actions={
                    servers.length > 0 && (
                        <>
                            {gateway && (
                                <Button
                                    type="button"
                                    variant="ghost"
                                    disabled={syncing}
                                    title={`Sends every server its WireGuard config again, starting with the gateway, ${gateway.name}`}
                                    onClick={sync}
                                >
                                    {syncing ? 'Syncing…' : 'Sync network'}
                                </Button>
                            )}
                            {add}
                        </>
                    )
                }
            />
            {servers.length > 0 && !gateway && (
                <p className="max-w-prose text-sm text-warning">
                    The WireGuard network has no gateway yet. Open the server that has an open UDP port and make it the
                    gateway under Setup.
                </p>
            )}
            <ServerList
                servers={servers}
                empty={
                    <EmptyState icon="servers" title="No servers yet">
                        <p>
                            Projects run on the hub&apos;s own machine until you add another one. Any Linux machine you
                            can reach over SSH works.
                        </p>
                        <div className="mt-4 flex flex-wrap justify-center gap-2">{add}</div>
                    </EmptyState>
                }
            />
            <AddServerDialog open={adding === 'server'} onClose={() => setAdding(null)} />
            <AddThisMachineDialog
                open={adding === 'local'}
                user={localUser}
                address={localAddress}
                onClose={() => setAdding(null)}
            />
        </AppLayout>
    );
}
