import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import DialogActions from '@/components/network/DialogActions';
import { hostsWhere } from '@/components/network/domains';
import OutsideRouteDialog from '@/components/network/OutsideRouteDialog';
import { usePending } from '@/components/network/usePending';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import Dialog, { DialogFor } from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import EntityName from '@/components/ui/EntityName';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import LogView from '@/components/ui/LogView';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import SelectField from '@/components/ui/SelectField';
import Time from '@/components/ui/Time';
import Status, { statusLabel } from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import type { Look } from '@/types/look';

interface Proxy {
    uuid: string;
    status: string;
    /** What the last push printed, or why it failed. */
    status_detail: string | null;
    /** Why the last push failed, in one line. */
    reason: string | null;
    synced_at: string | null;
    acme_email: string | null;
    public_address: string | null;
    lan_address: string | null;
    /** Which home that is, when the owner named it. */
    home_network: string | null;
    wg_address: string | null;
    dns: boolean;
    /** Whether a device on the local network finds the .lan and .home names it serves. */
    on_lan: boolean;
    server: { uuid: string; name: string } & Look;
    hosts: number;
    /** Where its services' names go when it is removed. */
    moves: {
        hostname: string;
        to: string;
        /** The DNS servers answer it. */
        local: boolean;
        /** The hub doesn't keep its DNS record. */
        by_hand: boolean;
    }[];
    /** Why it can't be removed yet. */
    kept_by: string | null;
}

interface Machine {
    uuid: string;
    name: string;
    host: string;
    docker: boolean;
}

/** A dot inside an address or a file name ends nothing. */
const firstSentence = (text: string) => text.split(/(?<=\.)\s+(?=\p{Lu})/u)[0] ?? text;

const columns: Column<Proxy>[] = [
    {
        id: 'server',
        label: 'Proxy on',
        value: (proxy) => proxy.server.name,
        cell: ({ server }) => <EntityName name={server.name} look={server} fallback="servers" />,
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'status',
        label: 'Status',
        value: (proxy) => proxy.status,
        cell: ({ status, reason }) => (
            <span className="block min-w-0">
                <Status value={status} />
                {reason && (
                    // What went wrong; the opened row also says what to do about it.
                    <span className="line-clamp-2 max-w-md min-w-[26ch] text-xs text-fg-muted" title={reason}>
                        <Breakable>{firstSentence(reason)}</Breakable>
                    </span>
                )}
            </span>
        ),
        filter: {
            kind: 'multi',
            options: ['running', 'failed'].map((value) => ({ value, label: statusLabel(value) })),
        },
        sortable: true,
        mobile: 'secondary',
    },
    {
        id: 'pushed',
        label: 'Last push',
        value: (proxy) => proxy.synced_at,
        cell: ({ synced_at }) =>
            synced_at ? (
                <>
                    <span className="md:hidden">Pushed </span>
                    <Time value={synced_at} />
                </>
            ) : (
                <span className="text-fg-muted">
                    Never<span className="md:hidden"> pushed</span>
                </span>
            ),
        filter: { kind: 'date' },
        sortable: true,
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'internet',
        label: 'Internet address',
        value: (proxy) => proxy.public_address,
        cell: ({ public_address }) =>
            public_address ?? <span className="font-sans text-fg-muted">No public endpoint</span>,
        searchable: true,
        mono: true,
    },
    {
        id: 'hosts',
        label: 'Hosts',
        value: (proxy) => proxy.hosts,
        cell: ({ hosts, server }) =>
            hosts > 0 ? (
                <Link href={hostsWhere('proxy', server.uuid)} className="text-accent-ink tabular-nums hover:underline">
                    {hosts}
                    <span className="sr-only"> hosts on {server.name}</span>
                </Link>
            ) : (
                <span className="text-fg-muted tabular-nums">0</span>
            ),
        sortable: true,
        align: 'end',
    },
    {
        id: 'lan',
        label: 'LAN address',
        value: (proxy) => proxy.lan_address,
        cell: ({ lan_address, home_network }) =>
            lan_address ? (
                <>
                    {lan_address}
                    {home_network && <span className="block font-sans text-xs text-fg-muted">in {home_network}</span>}
                </>
            ) : (
                <span className="font-sans text-fg-muted">Not set</span>
            ),
        searchable: true,
        mono: true,
        nowrap: true,
    },
    {
        id: 'wireguard',
        label: 'WireGuard address',
        value: (proxy) => proxy.wg_address,
        searchable: true,
        mono: true,
        visibility: 'optIn',
    },
    {
        id: 'dns',
        label: 'Runs a DNS server',
        value: (proxy) => proxy.dns,
        filter: { kind: 'boolean' },
        visibility: 'optIn',
    },
    {
        id: 'email',
        label: "Let's Encrypt email",
        value: (proxy) => proxy.acme_email,
        searchable: true,
        visibility: 'optIn',
    },
];

/** What goes with its DNS server, for the question before removing it. */
function withoutDns({ dns, lan_address, wg_address }: Proxy): string {
    if (!dns) return '';
    const addresses = [lan_address, wg_address].filter((address) => address !== null).join(' and ');

    return ` Its DNS server${addresses && ` at ${addresses}`} stops too, and whoever uses only that one can't look up any name, the internet's included: point routers and devices at another one first.`;
}

/** How long stopping it takes when others have to learn the new addresses first. */
function untilHeard(proxy: Proxy, proxies: Proxy[]): string {
    const others = proxies.some(({ uuid, dns }) => dns && uuid !== proxy.uuid);

    return others && proxy.moves.some(({ local }) => local)
        ? ' It stops about a minute after that, when devices have the new addresses.'
        : '';
}

/** What removing it does to the names it serves, for the question before it. */
function afterwards({ moves }: Proxy): string {
    if (moves.length === 0) return 'The names it serves stop answering at once.';
    const [first] = moves;
    const targets = [...new Set(moves.map(({ to }) => to))].join(', ');
    const byHand = moves.filter(({ by_hand }) => by_hand).map(({ hostname }) => hostname);
    const moved =
        moves.length === 1
            ? `${first?.hostname} moves to the proxy on ${targets} first.`
            : `Its ${moves.length} names, such as ${first?.hostname}, move to the ${targets.includes(',') ? 'proxies' : 'proxy'} on ${targets} first.`;

    const named =
        byHand.length > 3 ? `${byHand.slice(0, 3).join(', ')} and ${byHand.length - 3} more` : byHand.join(', ');

    return byHand.length === 0
        ? moved
        : `${moved} The hub doesn't keep the DNS records of ${named}: point them at the new address yourself.`;
}

export default function ProxiesIndex({ proxies, machines }: { proxies: Proxy[]; machines: Machine[] }) {
    const [installing, setInstalling] = useState(false);
    const [dialog, setDialog] = useState<{ kind: 'route' | 'lan'; proxy: Proxy } | null>(null);
    const [pending, during] = usePending();
    const close = () => setDialog(null);
    const failed = proxies.filter(({ status }) => status === 'failed').length;
    const add = machines.some(({ docker }) => !docker) && (
        <Button type="button" icon="add" onClick={() => setInstalling(true)}>
            Install a proxy
        </Button>
    );

    return (
        <AppLayout title="Proxies">
            <PageHeader
                icon="proxy"
                title="Proxies"
                description="Each takes the traffic for its hosts and passes it to the services behind them."
                actions={proxies.length > 0 && add}
            />
            <SectionNav section="network" label="Network" />

            <DataList
                id="proxies"
                label="Proxies"
                noun={['proxy', 'proxies']}
                rowId={(proxy) => proxy.uuid}
                columns={columns}
                initial={{ sort: [{ id: 'server', desc: false }] }}
                source={{ kind: 'client', rows: proxies }}
                href={(proxy) => `/servers/${proxy.server.uuid}`}
                pending={(proxy) => pending(proxy.uuid)}
                actions={(proxy) => ({
                    primary: {
                        label: 'Push config',
                        onSelect: () => router.post(`/proxies/${proxy.uuid}/syncs`, {}, during(proxy.uuid, 'pushing')),
                    },
                    menu: [
                        {
                            label: 'Add outside route',
                            icon: 'add',
                            onSelect: () => setDialog({ kind: 'route', proxy }),
                        },
                        {
                            label: proxy.lan_address ? 'Change the LAN address' : 'Set the LAN address',
                            icon: 'localDns',
                            onSelect: () => setDialog({ kind: 'lan', proxy }),
                        },
                        {
                            label: 'Remove',
                            icon: 'delete',
                            danger: true,
                            confirm: `Remove the proxy on ${proxy.server.name}? ${afterwards(proxy)}${untilHeard(proxy, proxies)}${withoutDns(proxy)} Its certificates stay on the server.`,
                            reason: proxy.kept_by,
                            onSelect: () => router.delete(`/proxies/${proxy.uuid}`, during(proxy.uuid, 'removing')),
                        },
                        // Only for one that didn't take the last push: any other can be stopped.
                        ...(proxy.status === 'failed'
                            ? [
                                  {
                                      label: 'Forget',
                                      icon: 'delete' as const,
                                      danger: true,
                                      hint: 'Its server is gone for good',
                                      confirm: `Forget the proxy on ${proxy.server.name}? Do this only if that server is off for good. ${afterwards(proxy)} Nothing is stopped there: if it comes back, its proxy may let people into domains that need a sign-in.`,
                                      reason: proxy.kept_by,
                                      onSelect: () =>
                                          router.delete(
                                              `/lost-proxies/${proxy.uuid}`,
                                              during(proxy.uuid, 'forgetting'),
                                          ),
                                  },
                              ]
                            : []),
                    ],
                })}
                expand={({ status, status_detail }) => (
                    <LogView
                        label={status === 'failed' ? 'Last error' : 'Last push'}
                        text={status_detail ?? ''}
                        empty="Nothing has been pushed yet"
                        className="max-h-60"
                    />
                )}
                // With more than one the rows would drown in logs; each says why under its status.
                openInitially={(proxy) => proxy.status === 'failed' && failed === 1}
                empty={
                    <EmptyState icon="proxy" title="No proxy yet">
                        {add ? (
                            <>
                                <p className="mb-4">
                                    A proxy takes the traffic for your domains and passes it to the services behind
                                    them.
                                </p>
                                {add}
                            </>
                        ) : (
                            <p>
                                A proxy needs a machine on WireGuard that runs Podman. Add one and connect it on the{' '}
                                <Link href="/servers" className="underline">
                                    Servers
                                </Link>{' '}
                                page first.
                            </p>
                        )}
                    </EmptyState>
                }
            />

            <InstallDialog machines={machines} open={installing} onClose={() => setInstalling(false)} />
            <DialogFor value={dialog?.kind === 'route' ? dialog.proxy : null}>
                {({ uuid, server, public_address, on_lan }) => (
                    <OutsideRouteDialog
                        proxies={[{ uuid, server: server.name, address: public_address, on_lan }]}
                        open
                        onClose={close}
                    />
                )}
            </DialogFor>
            <DialogFor value={dialog?.kind === 'lan' ? dialog.proxy : null}>
                {(proxy) => <LanAddressDialog proxy={proxy} onClose={close} />}
            </DialogFor>
        </AppLayout>
    );
}

function InstallDialog({ machines, open, onClose }: { machines: Machine[]; open: boolean; onClose: () => void }) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Install a proxy"
            description="Installs Traefik on that machine. It serves domains on ports 80 and 443, reaches services over WireGuard, and gets and renews certificates itself."
        >
            <Form
                action="/proxies"
                method="post"
                options={{ preserveScroll: true }}
                onSuccess={onClose}
                className="space-y-4"
            >
                {({ errors, processing }) => (
                    <>
                        <SelectField
                            label="Machine that routes the traffic"
                            name="server"
                            options={machines.map(({ uuid, name, host, docker }) => ({
                                value: uuid,
                                label: `${name} (${docker ? 'runs Docker, a proxy needs Podman' : host})`,
                                disabled: docker,
                            }))}
                            hint="Pick one with open ports, such as your VPS. Services on machines without open ports are reached through it."
                            error={errors.server}
                        />
                        <Field
                            label="Email for Let's Encrypt (optional)"
                            name="acme_email"
                            type="email"
                            error={errors.acme_email}
                        />
                        <details>
                            <summary className="tap cursor-pointer text-sm font-medium">What the machine needs</summary>
                            <p className="mt-2 text-xs text-fg-muted">
                                WireGuard connected. The rizzy-wg helper lets the hub&apos;s user bind ports 80 and up
                                and opens the proxy&apos;s ports in iptables; on a VPS, also allow TCP 80 and 443 in the
                                provider&apos;s firewall (Oracle: the subnet&apos;s security list).
                            </p>
                        </details>
                        <DialogActions
                            onClose={onClose}
                            processing={processing}
                            error={errors.install}
                            label="Install proxy"
                            busyLabel="Installing…"
                        />
                    </>
                )}
            </Form>
        </Dialog>
    );
}

function LanAddressDialog({ proxy, onClose }: { proxy: Proxy; onClose: () => void }) {
    return (
        <Dialog
            open
            onClose={onClose}
            title="Set the LAN address"
            description={`Where .lan and .home names lead: the address of ${proxy.server.name} on your home network.`}
        >
            <Form
                action={`/proxies/${proxy.uuid}`}
                method="put"
                options={{ preserveScroll: true }}
                onSuccess={onClose}
                className="space-y-4"
            >
                {({ errors, processing }) => (
                    <>
                        <Field
                            label="LAN address"
                            name="lan_address"
                            placeholder="192.168.1.5"
                            defaultValue={proxy.lan_address ?? ''}
                            error={errors.lan_address}
                        />
                        <div className="space-y-1.5">
                            <Field
                                label="Name of this home network (optional)"
                                name="home_network"
                                placeholder="Cabin"
                                maxLength={40}
                                defaultValue={proxy.home_network ?? ''}
                                autoComplete="off"
                                aria-describedby="home-network-help"
                                error={errors.home_network}
                            />
                            <p id="home-network-help" className="text-xs text-fg-muted">
                                Only when two of your homes use the same addresses, such as 192.168.1.x. Proxies in the
                                same home need the same name.
                            </p>
                        </div>
                        <DialogActions
                            onClose={onClose}
                            processing={processing}
                            label="Save address"
                            busyLabel="Saving…"
                        />
                    </>
                )}
            </Form>
        </Dialog>
    );
}
