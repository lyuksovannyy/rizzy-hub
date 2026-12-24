import { Link, router } from '@inertiajs/react';
import { useMemo, useState } from 'react';

import Breakable from '@/components/ui/Breakable';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import { reachLabel } from '@/lib/reach';
import type { Reach } from '@/lib/reach';

export type Protocol = 'http' | 'tcp' | 'udp';

/** A hostname a proxy serves, as the proxy page sends it. */
export interface ProxyRoute {
    domain: {
        uuid: string;
        hostname: string;
        protocol: Protocol;
        scope: Reach;
        /** Where an outside route leads; a service's own host has none. */
        target_host: string | null;
        target_https: boolean;
        port: number;
        public_port: number;
        srv_service: string | null;
        proxied: boolean;
        managed: boolean;
        created_at: string;
    };
    service: { uuid: string; name: string } | null;
}

/** The same with the machine its proxy runs on, so the hosts of every proxy fit in one list. */
export interface Host extends ProxyRoute {
    server: { uuid: string; name: string };
}

export const protocolLabel: Record<Protocol, string> = { http: 'HTTPS', tcp: 'Raw TCP', udp: 'Raw UDP' };

const OUTSIDE = 'outside';
const reaches: Reach[] = ['public', 'lan', 'internal'];
const protocols: Protocol[] = ['http', 'tcp', 'udp'];

/** What people type to reach it: raw ports are part of the address, 443 is not. */
const address = ({ domain }: Host) =>
    domain.protocol === 'http' ? domain.hostname : `${domain.hostname}:${domain.public_port}`;

function target({ domain, service }: Host): string {
    if (service) return service.name;
    const host = domain.target_host ?? '';
    return `${domain.target_https ? 'https://' : ''}${host.includes(':') ? `[${host}]` : host}`;
}

const columns: Column<Host>[] = [
    {
        id: 'host',
        label: 'Host',
        value: address,
        visibility: 'required',
        mono: true,
        // With the scheme, so an address pasted from the browser is found too.
        searchable: (host) => (host.domain.protocol === 'http' ? `https://${address(host)}/` : address(host)),
        sortable: true,
    },
    {
        id: 'target',
        label: 'Target',
        value: target,
        cell: (host) => (
            <span>
                {host.service ? (
                    <Link href={`/services/${host.service.uuid}`} className="text-accent-ink hover:underline">
                        {host.service.name}
                    </Link>
                ) : (
                    <span className="font-mono">
                        <Breakable>{target(host)}</Breakable>
                    </span>
                )}
                <span className="font-mono text-fg-muted">:{host.domain.port}</span>
            </span>
        ),
        searchable: (host) => `${target(host)}:${host.domain.port}`,
        sortable: true,
        mobile: 'secondary',
    },
    {
        id: 'reach',
        label: 'Reach',
        value: (host) => host.domain.scope,
        filter: { kind: 'multi', options: reaches.map((value) => ({ value, label: reachLabel[value] })) },
        sortable: true,
        sortValue: (host) => reaches.indexOf(host.domain.scope),
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'protocol',
        label: 'Protocol',
        value: (host) => host.domain.protocol,
        filter: { kind: 'multi', options: protocols.map((value) => ({ value, label: protocolLabel[value] })) },
        sortable: true,
        sortValue: (host) => protocols.indexOf(host.domain.protocol),
        nowrap: true,
    },
    {
        id: 'proxy',
        label: 'Proxy',
        value: (host) => host.server.name,
        cell: (host) => (
            <Link href={`/servers/${host.server.uuid}`} className="hover:underline">
                <Breakable>{host.server.name}</Breakable>
            </Link>
        ),
        filter: { kind: 'multi' },
        sortable: true,
    },
    {
        id: 'managed',
        label: 'Kept by the hub',
        value: (host) => host.domain.managed,
        cell: (host) => (host.domain.managed ? 'Yes' : <span className="text-fg-muted">No</span>),
        filter: { kind: 'boolean' },
        nowrap: true,
    },
    {
        id: 'cloudflare',
        label: 'Through Cloudflare',
        value: (host) => host.domain.proxied,
        filter: { kind: 'boolean' },
        visibility: 'optIn',
    },
    {
        id: 'port',
        label: 'Public port',
        value: (host) => host.domain.public_port,
        sortable: true,
        align: 'end',
        visibility: 'optIn',
    },
    {
        id: 'srv',
        label: 'SRV record',
        value: (host) => host.domain.srv_service,
        mono: true,
        visibility: 'optIn',
    },
    {
        id: 'added',
        label: 'Added',
        value: (host) => host.domain.created_at,
        filter: { kind: 'date' },
        sortable: true,
        visibility: 'optIn',
        nowrap: true,
    },
];

function groupingsFor(hosts: Host[]): ListGrouping<Host>[] {
    const services = new Map(hosts.map(({ service }) => [service?.uuid ?? OUTSIDE, service?.name ?? '']));
    const servers = new Map(hosts.map(({ server }) => [server.uuid, server.name]));

    return [
        {
            id: 'reach',
            label: 'Reach',
            // The name says the reach of an outside route too, because the Reach column is hidden here.
            key: (host) => (host.service ? '' : `${OUTSIDE}-`) + host.domain.scope,
            groups: [
                ...reaches.map((reach) => ({
                    key: `${OUTSIDE}-${reach}`,
                    label: `Outside routes, ${reachLabel[reach]}`,
                })),
                { key: 'public', label: reachLabel.public },
                { key: 'lan', label: reachLabel.lan },
                { key: 'internal', label: reachLabel.internal, collapsed: true },
            ],
        },
        {
            id: 'proxy',
            label: 'Proxy',
            key: (host) => host.server.uuid,
            format: (key) => servers.get(key) ?? key,
        },
        {
            id: 'service',
            label: 'Target service',
            key: (host) => host.service?.uuid ?? OUTSIDE,
            groups: [{ key: OUTSIDE, label: 'Outside the hub' }],
            format: (key) => services.get(key) ?? key,
        },
        {
            id: 'protocol',
            label: 'Protocol',
            key: (host) => host.domain.protocol,
            groups: protocols.map((key) => ({ key, label: protocolLabel[key] })),
        },
    ];
}

/** Every name the proxies serve. */
export default function HostList({ hosts }: { hosts: Host[] }) {
    const groupings = useMemo(() => groupingsFor(hosts), [hosts]);
    const [removing, setRemoving] = useState<ReadonlySet<string>>(new Set());
    // Takes seconds: the DNS records go first, then the proxy gets its new config over SSH.
    const remove = ({ domain }: Host) =>
        router.delete(`/service-domains/${domain.uuid}`, {
            preserveScroll: true,
            // Or the next removal would cancel this one's answer.
            async: true,
            onStart: () => setRemoving((current) => new Set(current).add(domain.uuid)),
            onFinish: () => setRemoving((current) => new Set([...current].filter((uuid) => uuid !== domain.uuid))),
        });

    return (
        <DataList
            id="hosts"
            label="Hosts"
            noun={['host', 'hosts']}
            rowId={(host) => host.domain.uuid}
            columns={columns}
            groupings={groupings}
            initial={{ group: 'reach', sort: [{ id: 'host', desc: false }] }}
            source={{ kind: 'client', rows: hosts }}
            href={(host) => (host.domain.protocol === 'http' ? `https://${host.domain.hostname}` : null)}
            pending={(host) => (removing.has(host.domain.uuid) ? 'removing' : null)}
            actions={(host) => ({
                menu: [
                    host.service && {
                        label: 'Open the service',
                        icon: 'projects',
                        href: `/services/${host.service.uuid}?tab=domains`,
                    },
                    {
                        label: 'Remove',
                        icon: 'delete',
                        danger: true,
                        confirm: `Remove ${address(host)}? It stops answering at once.`,
                        reason: host.domain.managed ? 'Kept by the hub. It goes when the service is removed.' : null,
                        onSelect: () => remove(host),
                    },
                ],
            })}
            empty={
                <EmptyState icon="domains" title="No hosts yet">
                    Attach a domain on a service&apos;s page, or add an outside route to something the hub didn&apos;t
                    deploy.
                </EmptyState>
            }
        />
    );
}
