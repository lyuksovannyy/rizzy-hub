import { Form, Link } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import DialogActions from '@/components/network/DialogActions';
import { Checkbox } from '@/components/ui/base/checkbox';
import Dialog, { DialogFor } from '@/components/ui/Dialog';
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
import { download } from '@/lib/unsavedText';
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
    /** The home network it is on, as `192.168.1.x`, and its name when the owner gave one. */
    home: { addresses: string; name: string | null } | null;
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
    /** Where machines inside WireGuard are sent; nothing when something else answers there. */
    address: string | null;
    taken: string | null;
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
        value: ({ dns_upstream }) =>
            dns_upstream
                .trim()
                .split(/[\s,]+/)
                .join(', '),
        searchable: true,
        mono: true,
    },
];

const reaches: Reach[] = ['lan', 'internal'];

function LanAnswers({ scope, lan }: LocalName) {
    if (scope === 'internal') {
        return (
            <span className="font-sans text-fg-muted">
                {/* The Reach column says it already; a phone's row has no such column. */}
                <span className="md:hidden">Only inside WireGuard</span>
                <span className="max-md:hidden">–</span>
            </span>
        );
    }
    if (lan.length === 0) return <span className="font-sans text-fg-muted">No DNS server on it</span>;
    const [first] = lan;
    if (first?.address && lan.every(({ address }) => address === first.address)) return first.address;

    // Servers of one home give the same answer, which stands there once.
    const answers = new Map<string, LanAnswer & { servers: string[] }>();
    for (const answer of lan) {
        const key = answer.address ?? `${answer.server}: ${answer.reason}`;
        const servers = [...(answers.get(key)?.servers ?? []), answer.server];
        answers.set(key, { ...answer, servers });
    }

    return [...answers].map(([key, { server, servers, address, reason }]) => (
        <span key={key} className="block">
            {address ? (
                <>
                    {address} <span className="font-sans text-xs text-fg-muted">at {servers.join(', ')}</span>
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
        cell: ({ address, taken }) =>
            address ?? <span className="font-sans text-fg-muted">Not reachable{taken && `: ${taken}`}</span>,
        searchable: true,
        searchLabel: 'WireGuard address',
        sortable: true,
        mono: true,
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

interface Home {
    addresses: string;
    name: string | null;
    servers: DnsServer[];
}

/** The proxies with a LAN address by the home network they are in, as the hub tells homes apart. */
function homesOf(servers: DnsServer[]): Home[] {
    const homes = new Map<string, Home>();
    for (const server of servers) {
        if (!server.home) continue;
        const { addresses, name } = server.home;
        const key = `${addresses} ${name?.toLowerCase() ?? ''}`;
        const home = homes.get(key) ?? { addresses, name, servers: [] };
        homes.set(key, { ...home, servers: [...home.servers, server] });
    }

    return [...homes.values()];
}

const HomeName = ({ addresses, name }: Pick<Home, 'addresses' | 'name'>) =>
    name ?? <span className="font-mono">{addresses}</span>;

/** Which address goes into which router: one from another home is out of its reach. */
function RouterAdvice({ homes }: { homes: Home[] }) {
    const answering = homes
        .map(({ servers, ...home }) => ({
            home,
            answersOn: servers.flatMap(({ dns, lan_address }) => (dns && lan_address ? lan_address : [])),
        }))
        .filter(({ answersOn }) => answersOn.length > 0);
    const [only] = answering;
    if (!only) return null;
    if (answering.length === 1) {
        return (
            <>
                Point your router&apos;s DNS, or a single device&apos;s, at{' '}
                <span className="font-mono">{only.answersOn.join(' or ')}</span>.
            </>
        );
    }

    return (
        <>
            Point each router&apos;s DNS at a server in its own home network:{' '}
            {answering.map(({ home, answersOn }, index) => (
                <span key={`${home.addresses} ${home.name}`}>
                    {index > 0 && '; '}
                    <span className="font-mono">{answersOn.join(' or ')}</span> in <HomeName {...home} />
                </span>
            ))}
            .
        </>
    );
}

export default function LocalDnsIndex({ servers, names }: { servers: DnsServer[]; names: LocalName[] }) {
    const [editing, setEditing] = useState<DnsServer | null>(null);
    const running = servers.filter(({ dns }) => dns);
    const homes = homesOf(servers);
    const takenForOne = homes.filter(({ name, servers }) => name === null && servers.length > 1);
    const onWireGuard = running.flatMap(({ wg_address }) => wg_address ?? []);
    const machines = new Map([...servers, ...names].map(({ server }) => [server.uuid, server]));
    const groupings: ListGrouping<LocalName>[] = [
        {
            id: 'proxy',
            label: 'Proxy',
            key: ({ server }) => server.uuid,
            format: (key) => machines.get(key)?.name ?? key,
            title: ({ key, label }) => <EntityName name={label} look={machines.get(key)} fallback="servers" />,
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
                        <RouterAdvice homes={homes} />{' '}
                        {onWireGuard.length > 0 && (
                            <>
                                Machines inside WireGuard ask{' '}
                                <span className="font-mono">{onWireGuard.join(' or ')}</span>.
                            </>
                        )}
                    </p>
                    <details className="max-w-prose text-sm">
                        <summary className="tap cursor-pointer font-medium">Learn more</summary>
                        <p className="mt-1 text-fg-muted">
                            Every server answers every local name, with the address that whoever asks can reach. If the
                            only one goes down, so does name lookup for whoever uses it, so run a second one in the same
                            home and give the router both.
                        </p>
                    </details>
                    {takenForOne.map(({ addresses, servers }) => (
                        <p key={addresses} className="max-w-prose text-xs text-fg-muted">
                            {servers.map(({ server }) => server.name).join(' and ')} count as one home network, because
                            their addresses are all in <span className="font-mono">{addresses}</span>. If they are in
                            different homes, say so with the LAN address under{' '}
                            <Link href="/proxies" className="underline">
                                Proxies
                            </Link>
                            .
                        </p>
                    ))}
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
                        <button
                            type="button"
                            onClick={() => download('/certificate-authority')}
                            className="text-accent-ink hover:underline"
                        >
                            download it
                        </button>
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

            <DialogFor value={editing}>
                {(edited) => (
                    <Dialog
                        open
                        onClose={() => setEditing(null)}
                        title="Change the DNS server"
                        description={`CoreDNS beside the proxy on ${edited.server.name}. It answers every local name and forwards the rest.`}
                    >
                        <DnsServerForm server={edited} onClose={() => setEditing(null)} />
                    </Dialog>
                )}
            </DialogFor>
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
