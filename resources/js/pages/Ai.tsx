import { Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { statusLabel } from '@/components/StatusDot';
import UninstallAgentDialog from '@/components/apps/UninstallAgentDialog';
import Badge from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import Menu, { MenuItem, MenuSeparator } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import Reason from '@/components/ui/Reason';
import AppLayout from '@/layouts/AppLayout';
import type { ProjectService, Server } from '@/types';
import Pagination, { usePagination } from '@/components/ui/Pagination';
import { Checkbox } from '@/components/ui/base/checkbox';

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

interface Harness {
    key: string;
    name: string;
    chosen: boolean;
}

interface Props {
    servers: Row[];
    harnesses: Harness[];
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

function Harnesses({ harnesses }: { harnesses: Harness[] }) {
    const [chosen, setChosen] = useState(() => harnesses.filter((h) => h.chosen).map((h) => h.key));
    const [saving, setSaving] = useState(false);
    const changed =
        chosen.join() !==
        harnesses
            .filter((h) => h.chosen)
            .map((h) => h.key)
            .join();
    const toggle = (key: string) =>
        setChosen((keys) =>
            keys.includes(key)
                ? keys.filter((k) => k !== key)
                : harnesses.map((h) => h.key).filter((k) => k === key || keys.includes(k)),
        );

    return (
        <div className="card space-y-3 text-sm">
            <div>
                <div className="font-medium">Coding agents</div>
                <div className="text-xs text-fg-subtle">
                    Installed in every instance and switched on in T3 Code. Saving redeploys them all.
                </div>
            </div>
            <div className="flex flex-wrap gap-x-5 gap-y-2">
                {harnesses.map((harness) => (
                    <label key={harness.key} className="flex items-center gap-2">
                        <Checkbox checked={chosen.includes(harness.key)} onCheckedChange={() => toggle(harness.key)} />
                        {harness.name}
                    </label>
                ))}
            </div>
            <Button
                reason={changed ? null : 'Nothing changed.'}
                disabled={saving}
                onClick={() =>
                    router.put(
                        '/ai/harnesses',
                        { harnesses: chosen },
                        { preserveScroll: true, onStart: () => setSaving(true), onFinish: () => setSaving(false) },
                    )
                }
            >
                Save and redeploy
            </Button>
        </div>
    );
}

export default function Ai({ servers, harnesses }: Props) {
    const installed = servers.filter((row) => row.instance).length;
    const missing = servers.filter((row) => !row.instance && row.server.wg_address).length;
    const page = usePagination(servers, 'ai-servers');
    const [uninstalling, setUninstalling] = useState<Parameters<typeof UninstallAgentDialog>[0]['target']>(null);

    return (
        <AppLayout title="AI">
            <PageHeader
                icon="ai"
                title="T3 Code"
                description={`On ${installed} of ${servers.length} servers`}
                actions={
                    <>
                        {installed > 1 && (
                            <Button
                                variant="ghost"
                                onClick={() => router.post('/ai/pairings', {}, { preserveScroll: true })}
                            >
                                Link now
                            </Button>
                        )}
                        {missing > 0 && (
                            <Button onClick={() => router.post('/ai/setup', {}, { preserveScroll: true })}>
                                {installed === 0 ? 'Set up' : `Set up on ${missing} more`}
                            </Button>
                        )}
                    </>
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
                {page.items.map(({ server, instance }) => (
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
                                        {instance.main && instance.address && (
                                            <span className="ml-2 text-xs text-fg-subtle">{instance.address}</span>
                                        )}
                                    </div>
                                    {instance.pairing && (
                                        <div className="truncate text-xs text-fg-subtle" title={instance.pairing}>
                                            {instance.pairing}
                                        </div>
                                    )}
                                </div>
                                <div className="flex items-center gap-1">
                                    {instance.main && (
                                        <Button
                                            reason={openBlocked(instance)}
                                            onClick={() => router.post(`/ai/servers/${server.uuid}/sign-in`)}
                                        >
                                            Open
                                        </Button>
                                    )}
                                    <Menu label={`Actions for T3 Code on ${server.name}`}>
                                        {(close) => (
                                            <>
                                                <MenuItem icon="projects" href={`/services/${instance.service.uuid}`}>
                                                    Open the service
                                                </MenuItem>
                                                {!instance.main && (
                                                    <MenuItem
                                                        icon="ai"
                                                        onSelect={() => {
                                                            close();
                                                            router.put(
                                                                `/ai/servers/${server.uuid}/main`,
                                                                {},
                                                                { preserveScroll: true },
                                                            );
                                                        }}
                                                    >
                                                        Make main
                                                    </MenuItem>
                                                )}
                                                <MenuSeparator />
                                                <MenuItem
                                                    icon="delete"
                                                    danger
                                                    onSelect={() => {
                                                        close();
                                                        setUninstalling({
                                                            server: server.uuid,
                                                            name: server.name,
                                                            main: instance.main,
                                                            others: installed - 1,
                                                        });
                                                    }}
                                                >
                                                    Uninstall
                                                </MenuItem>
                                            </>
                                        )}
                                    </Menu>
                                </div>
                                {instance.main && (
                                    <div className="basis-full">
                                        <Reason>{openBlocked(instance)}</Reason>
                                    </div>
                                )}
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
                <Pagination state={page} label="Servers" />
            </div>

            {installed > 0 && <Harnesses harnesses={harnesses} />}

            <div className="card max-w-3xl space-y-2 text-sm text-fg-muted">
                <p>
                    Set up puts T3 Code on every server in the WireGuard network, with the coding agents chosen above
                    inside, and links each one to the main instance as soon as it starts. Servers that join the network
                    later get it too, and the links are checked every hour.
                </p>
                <p>
                    You only open the main instance. The others listen on WireGuard alone and are reached from the main
                    one, where you pick which server an agent works on. Each server&apos;s agents still need your own
                    Claude or ChatGPT sign-in; the hub never sees those tokens.
                </p>
                <p>
                    Open signs this browser in with a one-time pairing link. To open the main instance from a device
                    outside WireGuard, give its service a public or LAN domain.
                </p>
            </div>
            <UninstallAgentDialog target={uninstalling} onClose={() => setUninstalling(null)} />
        </AppLayout>
    );
}
