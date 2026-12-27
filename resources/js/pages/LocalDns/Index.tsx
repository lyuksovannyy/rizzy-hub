import { Form, Link } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import DialogActions from '@/components/network/DialogActions';
import { Checkbox } from '@/components/ui/base/checkbox';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import EntityName from '@/components/ui/EntityName';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import Status from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import { reachLabel } from '@/lib/reach';
import type { Reach } from '@/lib/reach';
import type { Look } from '@/types/look';

interface Named {
    uuid: string;
    name: string;
}

/** The DNS server beside one proxy, running or not. */
interface DnsServer {
    uuid: string;
    dns: boolean;
    dns_upstream: string;
    lan_address: string | null;
    wg_address: string | null;
    server: Named & Look;
}

/** What devices on the home network of one DNS server are told; no address when they can't reach the name. */
interface LanAnswer {
    server: string;
    address: string | null;
    /** Why there is none. */
    reason: string | null;
}

interface LocalName {
    hostname: string;
    /** Where machines inside WireGuard are sent. */
    address: string | null;
    /** One for each DNS server on a home network; none for .internal names. */
    lan: LanAnswer[];
    scope: Reach;
    /** Whose proxy serves it. */
    server: Named & Look;
    service: (Named & Look) | null;
}

const addressesOf = ({ lan_address, wg_address }: DnsServer) => [lan_address, wg_address].filter((a) => a !== null);

const serverColumns: Column<DnsServer>[] = [
    {
        id: 'server',
        label: 'Beside the proxy on',
        value: ({ server }) => server.name,
        cell: ({ server }) => <EntityName name={server.name} look={server} fallback="servers" />,
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'status',
        label: 'DNS server',
        value: ({ dns }) => (dns ? 'on' : 'off'),
        cell: ({ dns }) => <Status value={dns ? 'on' : 'off'} />,
        filter: {
            kind: 'select',
            options: [
                { value: 'on', label: 'On' },
                { value: 'off', label: 'Off' },
            ],
        },
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'addresses',
        label: 'Answers on',
        value: addressesOf,
        cell: (server) =>
            !server.dns ? (
                <span className="font-sans text-fg-muted">Nothing while off</span>
            ) : (
                <>
                    {addressesOf(server).join(', ')}
                    {!server.lan_address && (
                        <span className="block font-sans text-xs text-fg-muted">
                            Only WireGuard: this proxy has no LAN address
                        </span>
                    )}
                </>
            ),
        searchable: true,
        mono: true,
        mobile: 'secondary',
    },
    {
        id: 'upstream',
        label: 'Forwards other names to',
        value: ({ dns_upstream }) => dns_upstream,
        searchable: true,
        mono: true,
    },
];

const reaches: Reach[] = ['lan', 'internal'];

function LanAnswers({ scope, lan }: LocalName) {
    if (scope === 'internal') return <span className="font-sans text-fg-muted">Only inside WireGuard</span>;
    if (lan.length === 0) return <span className="font-sans text-fg-muted">No DNS server on it</span>;
    const [first] = lan;
    if (first?.address && lan.every(({ address }) => address === first.address)) return first.address;

    return lan.map(({ server, address, reason }) => (
        <span key={server} className="block">
            {address ? (
                <>
                    {address} <span className="font-sans text-xs text-fg-muted">at {server}</span>
                </>
            ) : (
                <span className="font-sans text-fg-muted">
                    Not reachable from {server}&apos;s network{reason && `: ${reason}`}
                </span>
            )}
        </span>
    ));
}

const nameColumns: Column<LocalName>[] = [
    {
        id: 'name',
        label: 'Name',
        value: ({ hostname }) => hostname,
        visibility: 'required',
        searchable: true,
        sortable: true,
        mono: true,
    },
    {
        id: 'lan',
        label: 'On the local network',
        value: ({ lan }) => lan.flatMap(({ address }) => address ?? []),
        cell: (name) => <LanAnswers {...name} />,
        searchable: true,
        searchLabel: 'address',
        mono: true,
        mobile: 'secondary',
    },
    {
        id: 'address',
        label: 'Inside WireGuard',
        value: ({ address }) => address,
        searchable: true,
        searchLabel: 'WireGuard address',
        sortable: true,
        mono: true,
        nowrap: true,
    },
    {
        id: 'reach',
        label: 'Reach',
        value: ({ scope }) => scope,
        filter: { kind: 'multi', options: reaches.map((value) => ({ value, label: reachLabel[value] })) },
        sortable: true,
        nowrap: true,
    },
    {
        id: 'service',
        label: 'Service',
        value: ({ service }) => service?.name,
        cell: ({ service }) =>
            service ? (
                <EntityName
                    name={service.name}
                    look={service}
                    fallback="services"
                    href={`/services/${service.uuid}?tab=domains`}
                />
            ) : (
                <span className="text-fg-muted">Outside the hub</span>
            ),
        searchable: true,
        sortable: true,
    },
    {
        id: 'proxy',
        label: 'Proxy',
        value: ({ server }) => server.name,
        cell: ({ server }) => <EntityName name={server.name} look={server} fallback="servers" />,
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
    },
];

export default function LocalDnsIndex({ servers, names }: { servers: DnsServer[]; names: LocalName[] }) {
    const [editing, setEditing] = useState<DnsServer | null>(null);
    const running = servers.filter(({ dns }) => dns);
    const atHome = running.flatMap(({ lan_address }) => lan_address ?? []);
    const onWireGuard = running.flatMap(({ wg_address }) => wg_address ?? []);
    const machines = new Map(servers.map(({ server }) => [server.uuid, server.name]));
    const groupings: ListGrouping<LocalName>[] = [
        {
            id: 'proxy',
            label: 'Proxy',
            key: ({ server }) => server.uuid,
            format: (key) => machines.get(key) ?? key,
        },
        {
            id: 'reach',
            label: 'Reach',
            key: ({ scope }) => scope,
            groups: reaches.map((key) => ({ key, label: reachLabel[key] })),
        },
    ];

    return (
        <AppLayout title="Local DNS">
            <PageHeader
                icon="localDns"
                title="Local DNS"
                description={
                    <>
                        The hub&apos;s own DNS servers for .lan, .home and .internal names. Public records live under{' '}
                        <Link href="/domains" className="underline">
                            Public DNS
                        </Link>
                        .
                    </>
                }
            />
            <SectionNav section="network" label="Network" />

            <section aria-labelledby="dns-servers-title" className="space-y-3">
                <div className="space-y-1">
                    <h2 id="dns-servers-title" className="text-base font-medium">
                        DNS servers
                    </h2>
                    <p className="max-w-prose text-sm text-fg-muted">
                        {running.length === 0 && 'Turn one on, then point your router or a device at it.'}
                        {atHome.length > 0 && (
                            <>
                                Point your router&apos;s DNS, or a single device&apos;s, at{' '}
                                <span className="font-mono">{atHome.join(' or ')}</span>.
                            </>
                        )}{' '}
                        {onWireGuard.length > 0 && (
                            <>
                                Machines inside WireGuard ask{' '}
                                <span className="font-mono">{onWireGuard.join(' or ')}</span>.
                            </>
                        )}{' '}
                        Every server answers every local name, with the address that whoever asks can reach. If the only
                        one goes down, so does name lookup for whoever uses it, so run a second one and give the router
                        both.
                    </p>
                </div>
                <DataList
                    id="dns-servers"
                    label="DNS servers"
                    noun={['DNS server', 'DNS servers']}
                    rowId={({ uuid }) => uuid}
                    columns={serverColumns}
                    initial={{ sort: [{ id: 'server', desc: false }] }}
                    source={{ kind: 'client', rows: servers }}
                    actions={(server) => ({
                        primary: {
                            label: server.dns ? 'Change' : 'Turn on',
                            onSelect: () => setEditing(server),
                        },
                    })}
                    empty={
                        <EmptyState icon="localDns" title="No DNS server yet">
                            <p>
                                A DNS server runs beside a proxy.{' '}
                                <Link href="/proxies" className="underline">
                                    Install a proxy
                                </Link>{' '}
                                first.
                            </p>
                        </EmptyState>
                    }
                />
            </section>

            <section aria-labelledby="local-names-title" className="space-y-3">
                <div className="space-y-1">
                    <h2 id="local-names-title" className="text-base font-medium">
                        Names they answer
                    </h2>
                    <p className="max-w-prose text-sm text-fg-muted">
                        Trust the hub&apos;s authority once per device, so these names open over HTTPS without warnings:{' '}
                        <a href="/certificate-authority" className="text-accent-ink hover:underline">
                            download it
                        </a>
                        .
                    </p>
                </div>
                <DataList
                    id="local-names"
                    label="Local names"
                    noun={['name', 'names']}
                    rowId={({ server, hostname }) => `${server.uuid}:${hostname}`}
                    columns={nameColumns}
                    groupings={groupings}
                    initial={{ group: 'proxy', sort: [{ id: 'name', desc: false }] }}
                    source={{ kind: 'client', rows: names }}
                    empty={
                        <EmptyState icon="localDns" title="No local names yet">
                            Give a service a domain ending in .lan or .home, or choose an .internal name, and it is
                            listed here.
                        </EmptyState>
                    }
                />
            </section>

            <Dialog
                open={editing !== null}
                onClose={() => setEditing(null)}
                title="Change the DNS server"
                description={`CoreDNS beside the proxy on ${editing?.server.name ?? 'this machine'}. It answers every local name and forwards the rest.`}
            >
                {editing && <DnsServerForm server={editing} onClose={() => setEditing(null)} />}
            </Dialog>
        </AppLayout>
    );
}

function DnsServerForm({ server, onClose }: { server: DnsServer; onClose: () => void }) {
    return (
        <Form
            action={`/local-dns/${server.uuid}`}
            method="put"
            options={{ preserveScroll: true }}
            onSuccess={onClose}
            className="space-y-4"
        >
            {({ errors, processing }) => (
                <>
                    <label className="tap-line flex items-center gap-2 text-sm">
                        {/* Someone who pressed "Turn on" gets it ticked; saving is still their step. */}
                        <Checkbox name="dns" value="1" defaultChecked /> Run a DNS server here
                    </label>
                    <Field
                        label="Forward other names to"
                        name="dns_upstream"
                        placeholder="1.1.1.1 9.9.9.9"
                        defaultValue={server.dns_upstream}
                        autoComplete="off"
                        spellCheck={false}
                        error={errors.dns_upstream}
                    />
                    {!server.lan_address && (
                        <p className="text-xs text-fg-muted">
                            Without a LAN address, set on the Proxies tab, it only answers over WireGuard.
                        </p>
                    )}
                    <DialogActions
                        onClose={onClose}
                        processing={processing}
                        error={errors.dns}
                        label="Save DNS server"
                        busyLabel="Saving…"
                    />
                </>
            )}
        </Form>
    );
}
