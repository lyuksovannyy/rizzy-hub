import { router } from '@inertiajs/react';
import { useState } from 'react';

import DangerTab from '@/components/servers/DangerTab';
import EditServerDialog from '@/components/servers/EditServerDialog';
import OverviewTab from '@/components/servers/OverviewTab';
import type { ServerProxy } from '@/components/servers/OverviewTab';
import SetupTab from '@/components/servers/SetupTab';
import type { ServerTask } from '@/components/servers/SetupTab';
import WireGuardCard from '@/components/servers/WireGuardCard';
import Button from '@/components/ui/Button';
import Menu, { MenuItem } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import Status from '@/components/ui/Status';
import Tabs, { TabPanel, useTab } from '@/components/ui/Tabs';
import AppLayout from '@/layouts/AppLayout';
import type { Preflight, Server } from '@/types';
import type { Figures, Look } from '@/types/health';
import type { Gateway, HostedRow, ServerRow } from '@/types/inventories';

const tabKeys = ['overview', 'setup', 'danger'] as const;

export default function ServerShow({
    server,
    preflight,
    gateway,
    bootstrap,
    bootstrapScript,
    proxy,
    restorable,
    hosted,
    looks,
    stores_backups,
    kept,
}: {
    server: Server & Figures & Pick<ServerRow, 'status_detail'>;
    preflight: Preflight | null;
    gateway: Gateway | null;
    bootstrap: string;
    bootstrapScript: string;
    proxy: ServerProxy | null;
    restorable: string[];
    hosted: HostedRow[];
    looks: Look[];
    /** A destination for backups is on it. */
    stores_backups: boolean;
    kept: string | null;
}) {
    const ready = server.status === 'ready';
    // Until it is ready, setting it up is what the page is for.
    const [tab, setTab] = useTab(tabKeys, ready ? 'overview' : 'setup');
    const [running, setRunning] = useState<ServerTask | null>(null);
    const [editing, setEditing] = useState(false);
    // Once it is ready the steps are out of the way, unless someone is on them or asks for them.
    const settingUp = !ready || tab === 'setup';

    const run = (task: ServerTask) =>
        router.post(
            `/servers/${server.uuid}/${task}`,
            {},
            { preserveScroll: true, onStart: () => setRunning(task), onFinish: () => setRunning(null) },
        );
    const wireguard = (title: string, primary: boolean) => (
        <WireGuardCard
            title={title}
            server={server}
            gateway={gateway}
            bootstrap={bootstrap}
            bootstrapScript={bootstrapScript}
            primary={primary}
            busy={running !== null}
            connecting={running === 'wireguard'}
            onConnect={() => run('wireguard')}
        />
    );

    return (
        <AppLayout title={server.name} crumbs={[{ label: server.name }]}>
            <PageHeader
                icon="servers"
                title={server.name}
                description={
                    <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
                        <Status
                            value={running === 'checks' ? 'checking' : server.status}
                            kind="server"
                            variant="badge"
                        />
                        {server.local && <span>This machine</span>}
                        {server.wg_gateway && <span>Gateway</span>}
                        <span className="font-mono">{server.wg_address}</span>
                    </span>
                }
                actions={
                    <>
                        <Button href={`/servers/${server.uuid}/terminal`} variant="ghost">
                            Terminal
                        </Button>
                        {tab !== 'setup' && (
                            <Button type="button" disabled={running !== null} onClick={() => run('checks')}>
                                {running === 'checks' ? 'Checking…' : 'Check server'}
                            </Button>
                        )}
                        <Menu label={`Actions for ${server.name}`}>
                            {() => (
                                <>
                                    <MenuItem icon="containers" href={`/containers?server=${server.uuid}`}>
                                        Containers
                                    </MenuItem>
                                    {stores_backups && (
                                        <MenuItem icon="s3" href="/s3">
                                            S3 storage
                                        </MenuItem>
                                    )}
                                    <MenuItem icon="note" onSelect={() => setEditing(true)}>
                                        Edit connection
                                    </MenuItem>
                                    {!settingUp && (
                                        <MenuItem icon="settings" onSelect={() => setTab('setup')}>
                                            Show setup steps
                                        </MenuItem>
                                    )}
                                </>
                            )}
                        </Menu>
                    </>
                }
            />

            {server.status_detail && running !== 'checks' && (
                <p className="max-w-prose text-sm wrap-anywhere text-danger">
                    The last check could not reach it: {server.status_detail}
                </p>
            )}

            <Tabs
                label="Server"
                tabs={[
                    { key: 'overview', label: 'Overview', icon: 'servers' },
                    ...(settingUp ? [{ key: 'setup' as const, label: 'Setup', icon: 'settings' as const }] : []),
                    { key: 'danger', label: 'Danger', icon: 'warning' },
                ]}
                value={tab}
                onChange={setTab}
            >
                <TabPanel tab="overview">
                    <OverviewTab
                        server={server}
                        preflight={preflight}
                        gateway={gateway}
                        proxy={proxy}
                        hosted={hosted}
                        looks={looks}
                        running={running}
                        onRun={run}
                        onEdit={() => setEditing(true)}
                        wireguard={!settingUp && wireguard('WireGuard', false)}
                    />
                </TabPanel>
                {settingUp && (
                    <TabPanel tab="setup">
                        <SetupTab
                            server={server}
                            preflight={preflight}
                            running={running}
                            onRun={run}
                            wireguard={wireguard('3. Join the network', ready)}
                        />
                    </TabPanel>
                )}
                <TabPanel tab="danger">
                    <DangerTab server={server} restorable={restorable} kept={kept} running={running} onRun={run} />
                </TabPanel>
            </Tabs>

            <EditServerDialog server={server} open={editing} onClose={() => setEditing(false)} />
        </AppLayout>
    );
}
