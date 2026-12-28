import { Link } from '@inertiajs/react';

import { domainOf, OTHER } from '@/components/network/domains';
import { groupOf, kindLabel } from '@/components/network/middlewares';
import type { PickedMiddleware } from '@/components/network/middlewares';
import { pairOf } from '@/components/network/ports';
import Breakable from '@/components/ui/Breakable';
import EntityIcon from '@/components/ui/EntityIcon';
import EntityName from '@/components/ui/EntityName';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import Status, { statusLabel } from '@/components/ui/Status';
import { colorClass } from '@/lib/entityIcon';
import { reachLabel, reachSentence } from '@/lib/reach';
import type { Reach } from '@/lib/reach';
import { cn } from '@/lib/utils';
import type { Look } from '@/types/look';

export type Protocol = 'http' | 'tcp' | 'udp';

/**
 * `closed`: it should ask for a sign-in, but its Authentik can't answer, so it answers 503.
 * `pending`: its proxy hasn't confirmed the latest change, so the hub can't tell what visitors meet.
 * `setup`: its sign-in was just asked for, and it stays open until Authentik knows the host.
 * `starting`: the same for a host that started closed, and it stays closed until then.
 */
export type Guard = 'open' | 'guarded' | 'closed' | 'pending' | 'setup' | 'starting';

type Named = { uuid: string; name: string } & Partial<Look>;

/** A hostname a proxy serves, as the hosts page sends it. */
export interface Host {
    uuid: string;
    hostname: string;
    protocol: Protocol;
    scope: Reach;
    port: number;
    /** The port in the container behind it; an outside route has none, and it may be unknown. */
    container_port: number | null;
    /** Whether a device on the local network finds a .lan or .home name; null for the others. */
    on_lan: boolean | null;
    public_port: number;
    /** Where an outside route leads; a service's own host has none. */
    target_host: string | null;
    target_https: boolean;
    srv_service: string | null;
    proxied: boolean;
    managed: boolean;
    created_at: string;
    guard: Guard;
    /** The Authentik install that asks. */
    authentik: string | null;
    /** What else a request goes through first. */
    middlewares: PickedMiddleware[];
    /** Its proxy isn't known to have the latest change of them, so the ones before may still act. */
    middlewares_pending: boolean;
    /** `proxy`: the proxy fetched it itself, so the hub can't tell how it is. Raw ports have none. */
    certificate?: { state: string; expires_at: string | null } | null;
    /** The DNS records the hub made for it. */
    records: string[];
    service: Named | null;
    project: Named | null;
    /** The machine its proxy runs on. */
    server: { uuid: string; name: string } & Partial<Look>;
    /** The proxy itself. */
    proxy: string;
    proxy_status: string;
    /** Why its last update failed. */
    proxy_reason?: string | null;
}

/** A proxy an outside route can be reached from. */
export interface ProxyChoice {
    uuid: string;
    /** The machine it runs on. */
    server: string;
    /** Where the internet reaches it. */
    address: string | null;
    /** Whether a device on the local network finds the .lan and .home names it serves. */
    on_lan?: boolean;
}

export const protocolLabel: Record<Protocol, string> = { http: 'HTTPS', tcp: 'Raw TCP', udp: 'Raw UDP' };

/** What decides who gets in: the sign-in, and the middlewares that are about that. */
type Access = Guard | 'basic_auth' | 'ip_allow';
const accessLabel: Record<Access, string> = {
    basic_auth: kindLabel.basic_auth,
    ip_allow: kindLabel.ip_allow,
    open: 'No sign-in',
    guarded: 'Authentik',
    closed: 'Closed, no Authentik',
    pending: 'Waits for the proxy',
    setup: 'Being set up',
    starting: 'Being set up, closed until then',
};

const OUTSIDE = 'outside';
const reaches: Reach[] = ['public', 'lan', 'internal'];
const protocols: Protocol[] = ['http', 'tcp', 'udp'];
const accesses: Access[] = ['pending', 'setup', 'starting', 'closed', 'guarded', 'basic_auth', 'ip_allow', 'open'];
const certificateStates = ['expired', 'expiring', 'waiting', 'valid', 'proxy'];
const certificateLabel = (state: string) => (state === 'proxy' ? 'Kept by the proxy' : statusLabel(state));

/** What people type to reach it: raw ports are part of the address, 443 is not. */
export const addressOf = (host: Host) =>
    host.protocol === 'http' ? host.hostname : `${host.hostname}:${host.public_port}`;

export const urlOf = (host: Host) => (host.protocol === 'http' ? `https://${host.hostname}` : null);

/** `scheme` says too whether an outside target speaks HTTPS. */
export function targetOf({ service, target_host, target_https }: Host, scheme = true): string {
    if (service) return service.name;
    const host = target_host ?? '';
    return `${scheme && target_https ? 'https://' : ''}${host.includes(':') ? `[${host}]` : host}`;
}

/** Whether it is about who gets in. */
const isAccess = ({ kind }: PickedMiddleware) => groupOf[kind] === 'access';
const accessRules = ({ middlewares }: Host) => middlewares.filter(isAccess);

/** Open is only a host without a sign-in and without a rule of its own. */
function accessOf(host: Host): Access[] {
    const rules = accessRules(host).map(({ kind }) => kind as Access);
    const waits = host.middlewares_pending && rules.length > 0;

    return [
        ...(waits ? (['pending'] as const) : []),
        ...(host.guard === 'open' && rules.length > 0 ? [] : [host.guard]),
        ...rules,
    ];
}

/** The proxy may still do what it did before. */
const Waits = () => <Status value="pending" detail="waits for the proxy" />;

function SignInCell({ host }: { host: Host }) {
    const { guard } = host;
    const rules = accessRules(host);

    return (
        <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
            {guard === 'closed' ? (
                <Status value="failed" detail="no Authentik" />
            ) : guard === 'pending' ? (
                <Waits />
            ) : guard === 'setup' ? (
                <Status value="setting_up" detail="still open" />
            ) : guard === 'starting' ? (
                <Status value="setting_up" detail="closed until then" />
            ) : guard === 'guarded' ? (
                accessLabel.guarded
            ) : (
                rules.length === 0 && <span className="text-fg-muted">{accessLabel.open}</span>
            )}
            {rules.map(({ value, name, kind, readable }) => (
                <span key={value} className="inline-flex flex-wrap gap-x-2 wrap-anywhere">
                    {kindLabel[kind]}: {name}
                    {!readable && <Status value="unreadable" detail="closed" />}
                </span>
            ))}
            {host.middlewares_pending && guard !== 'pending' && rules.length > 0 && <Waits />}
        </span>
    );
}

const isAddress = (target: string | null) => /^[\d.]+$/.test(target ?? '');

const dnsLabel = { hub: 'Kept by the hub', you: 'Kept by you', local: 'Answered by the hub’s DNS' };

/** Who keeps its DNS up to date. */
const dnsOf = ({ scope, records }: Host) => (scope !== 'public' ? 'local' : records.length > 0 ? 'hub' : 'you');

const columns = {
    host: {
        id: 'host',
        label: 'Host',
        value: addressOf,
        visibility: 'required',
        mono: true,
        // With the scheme, so an address pasted from the browser is found too.
        searchable: (host) => (host.protocol === 'http' ? `https://${addressOf(host)}/` : addressOf(host)),
        sortable: true,
    },
    target: {
        id: 'target',
        label: 'Target',
        value: (host) => targetOf(host),
        cell: (host) => (
            <div>
                {host.service ? (
                    // The port goes on in the name's own text, so it wraps with its last word.
                    <span className="flex max-w-full gap-1.5">
                        <span className="flex h-lh shrink-0 items-center">
                            <EntityIcon icon={host.service.icon} color={host.service.color} fallback="services" />
                        </span>
                        <span className="min-w-0">
                            <Link
                                href={`/services/${host.service.uuid}`}
                                className={cn(
                                    'relative z-1 decoration-fg-subtle underline-offset-4 hover:underline',
                                    host.service.color ? colorClass[host.service.color] : 'text-fg',
                                )}
                            >
                                <Breakable>{host.service.name}</Breakable>
                            </Link>
                            <span className="font-mono text-fg-muted">:{host.port}</span>
                        </span>
                    </span>
                ) : (
                    // Half an IPv4 address on each line reads as two numbers.
                    <span className={cn('font-mono', isAddress(host.target_host) && 'whitespace-nowrap')}>
                        {isAddress(host.target_host) ? targetOf(host) : <Breakable>{targetOf(host)}</Breakable>}
                    </span>
                )}
                {!host.service && <span className="font-mono text-fg-muted">:{host.port}</span>}
            </div>
        ),
        searchable: (host) => `${targetOf(host)}:${host.port}`,
        sortable: true,
        mobile: 'secondary',
    },
    port: {
        id: 'port',
        label: 'Service port',
        value: (host) => host.port,
        sortable: true,
        mobile: 'secondary',
        cell: (host) => <span className="font-mono">{pairOf(host)}</span>,
    },
    protocol: {
        id: 'protocol',
        label: 'Protocol',
        value: (host) => host.protocol,
        filter: { kind: 'multi', options: protocols.map((value) => ({ value, label: protocolLabel[value] })) },
        sortable: true,
        sortValue: (host) => protocols.indexOf(host.protocol),
        nowrap: true,
    },
    guard: {
        id: 'guard',
        label: 'Sign-in',
        value: accessOf,
        cell: (host) => <SignInCell host={host} />,
        filter: { kind: 'multi', options: accesses.map((value) => ({ value, label: accessLabel[value] })) },
        sortable: true,
        sortValue: (host) => Math.min(...accessOf(host).map((access) => accesses.indexOf(access))),
        mobile: 'secondary',
    },
    middlewares: {
        id: 'middlewares',
        label: 'Middlewares',
        value: (host) => host.middlewares.map(({ value }) => value),
        // Who gets in stands in the Sign-in column, with whether the proxy knows it yet.
        cell: (host) => (
            <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
                {host.middlewares.every(isAccess) && (
                    <span className="text-fg-muted">{host.middlewares.length === 0 ? 'None' : 'Only the sign-in'}</span>
                )}
                {host.middlewares
                    .filter((one) => !isAccess(one))
                    .map(({ value, name, kind, readable }) => (
                        <span
                            key={value}
                            title={kindLabel[kind]}
                            className="inline-flex flex-wrap gap-x-2 wrap-anywhere"
                        >
                            {name}
                            {!readable && <Status value="unreadable" />}
                        </span>
                    ))}
                {host.middlewares_pending && accessRules(host).length === 0 && <Waits />}
            </span>
        ),
        searchable: ({ middlewares }) => middlewares.map(({ name }) => name).join(' '),
        visibility: 'optIn',
    },
    certificate: {
        id: 'certificate',
        label: 'Certificate',
        value: (host) => host.certificate?.state,
        cell: ({ certificate }) =>
            !certificate ? (
                <span className="text-fg-muted">None, raw port</span>
            ) : certificate.state === 'proxy' ? (
                <span className="text-fg-muted">{certificateLabel('proxy')}</span>
            ) : (
                <Status value={certificate.state} />
            ),
        filter: {
            kind: 'multi',
            options: certificateStates.map((value) => ({ value, label: certificateLabel(value) })),
        },
        sortable: true,
        sortValue: (host) => (host.certificate ? certificateStates.indexOf(host.certificate.state) : null),
        nowrap: true,
    },
    proxy: {
        id: 'proxy',
        label: 'Proxy',
        // Two servers may share a name.
        value: ({ server }) => server.uuid,
        cell: ({ server, proxy_status, proxy_reason }) => (
            <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
                <EntityName name={server.name} look={server} fallback="servers" />
                {proxy_status === 'failed' && <Status value="failed" />}
                {proxy_reason && (
                    <span className="line-clamp-2 w-full max-w-[32ch] text-xs text-fg-muted" title={proxy_reason}>
                        {proxy_reason}
                    </span>
                )}
            </span>
        ),
        filter: { kind: 'multi' },
        searchable: ({ server }) => server.name,
        sortable: true,
        sortValue: (host) => host.server.name,
    },
    reach: {
        id: 'reach',
        label: 'Reach',
        value: (host) => host.scope,
        filter: { kind: 'multi', options: reaches.map((value) => ({ value, label: reachLabel[value] })) },
        sortable: true,
        sortValue: (host) => reaches.indexOf(host.scope),
        nowrap: true,
    },
    project: {
        id: 'project',
        label: 'Project',
        value: (host) => host.project?.name,
        cell: ({ project }) =>
            project && (
                <EntityName name={project.name} look={project} fallback="projects" href={`/projects/${project.uuid}`} />
            ),
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
        visibility: 'optIn',
    },
    dns: {
        id: 'dns',
        label: 'DNS records',
        value: dnsOf,
        cell: (host) =>
            host.records.length > 0 ? (
                <span className="font-mono text-xs">
                    <Breakable>{host.records.join(', ')}</Breakable>
                </span>
            ) : (
                <span className="text-fg-muted">{dnsLabel[dnsOf(host)]}</span>
            ),
        filter: { kind: 'multi', options: Object.entries(dnsLabel).map(([value, label]) => ({ value, label })) },
        visibility: 'optIn',
    },
    managed: {
        id: 'managed',
        label: 'Kept by the hub',
        value: (host) => host.managed,
        filter: { kind: 'boolean' },
        visibility: 'optIn',
        nowrap: true,
    },
    cloudflare: {
        id: 'cloudflare',
        label: 'Through Cloudflare',
        value: (host) => host.proxied,
        filter: { kind: 'boolean' },
        visibility: 'optIn',
    },
    publicPort: {
        id: 'public-port',
        label: 'Public port',
        value: (host) => host.public_port,
        sortable: true,
        align: 'end',
        visibility: 'optIn',
    },
    srv: {
        id: 'srv',
        label: 'SRV record',
        value: (host) => host.srv_service,
        mono: true,
        visibility: 'optIn',
    },
    added: {
        id: 'added',
        label: 'Added',
        value: (host) => host.created_at,
        sortable: true,
        visibility: 'optIn',
        nowrap: true,
    },
} satisfies Record<string, Column<Host>>;

const byLabel = (names: Map<string, string>) =>
    [...names].map(([value, label]) => ({ value, label })).sort((a, b) => a.label.localeCompare(b.label));

/** The proxies by the names of their servers. */
const proxyColumn = (hosts: Host[]): Column<Host> => ({
    ...columns.proxy,
    filter: { kind: 'multi', options: byLabel(new Map(hosts.map(({ server }) => [server.uuid, server.name]))) },
});

/** By name, not by the identifier behind it. */
const middlewareColumn = (hosts: Host[]): Column<Host> => {
    const picked = hosts.flatMap((row) => row.middlewares.map(({ value, name }) => [value, name] as const));

    return { ...columns.middlewares, filter: { kind: 'multi', options: byLabel(new Map(picked)) } };
};

/** The hosts of every proxy. `zones` are the DNS zones names are filed under, once they are known. */
export function hostColumns(hosts: Host[], zones: string[] | undefined): Column<Host>[] {
    const { host, target, protocol, guard, certificate, reach, project } = columns;
    const { dns, managed, cloudflare, publicPort, srv, added } = columns;
    const domain: Column<Host> = {
        id: 'domain',
        label: 'Domain',
        value: ({ hostname }) => domainOf(hostname, zones),
        filter: { kind: 'multi' },
        sortable: true,
        visibility: 'optIn',
    };

    return [
        host,
        target,
        reach,
        protocol,
        guard,
        middlewareColumn(hosts),
        certificate,
        proxyColumn(hosts),
        domain,
        project,
        dns,
        managed,
        cloudflare,
        publicPort,
        srv,
        added,
    ];
}

/** Who can open it, in words. */
const reachOf = ({ scope, on_lan }: Host) => reachSentence(scope, on_lan ?? true);

/** The hosts of one service: its port instead of its name, and under each name who can open it. */
export const serviceHostColumns = (hosts: Host[]): Column<Host>[] => [
    {
        ...columns.host,
        name: addressOf,
        cell: (host) => (
            <>
                <Breakable>{addressOf(host)}</Breakable>
                <span className="block font-sans text-xs font-normal text-fg-muted">{reachOf(host)}</span>
            </>
        ),
    },
    columns.port,
    columns.protocol,
    columns.guard,
    { ...columns.middlewares, visibility: undefined },
    proxyColumn(hosts),
    columns.dns,
    { ...columns.reach, visibility: 'optIn' },
    columns.managed,
    columns.cloudflare,
    columns.publicPort,
    columns.srv,
    columns.added,
];

/** By who can reach it, which is what a person checks first. Outside wins, so no host is in two groups. */
export const reachGrouping: ListGrouping<Host> = {
    id: 'reach',
    label: 'Reach',
    // The name says the reach of an outside route too, because the Reach column is hidden here.
    key: (host) => (host.service ? '' : `${OUTSIDE}-`) + host.scope,
    groups: [
        ...reaches.map((reach) => ({
            key: `${OUTSIDE}-${reach}`,
            label: `Outside routes, ${reachLabel[reach]}`,
        })),
        { key: 'public', label: reachLabel.public },
        { key: 'lan', label: reachLabel.lan },
        { key: 'internal', label: reachLabel.internal, collapsed: true },
    ],
};

/** `unread` are the DNS accounts whose zones could not be read. */
export function hostGroupings(hosts: Host[], zones: string[] | undefined, unread: string[]): ListGrouping<Host>[] {
    const named = new Map<string | null, { name: string } & Partial<Look>>();
    for (const { project, server } of hosts) {
        for (const one of [project, server]) if (one) named.set(one.uuid, one);
    }
    const format = (key: string) => named.get(key)?.name ?? key;
    const title = (fallback: 'servers' | 'projects') =>
        function Title({ key, label }: { key: string; label: string }) {
            const look = named.get(key);
            return look ? <EntityName name={label} look={look} fallback={fallback} /> : label;
        };
    const domains = [...new Set(hosts.map(({ hostname }) => domainOf(hostname, zones)))];
    const other = unread.length > 0 ? `Could not read the zones of ${unread.join(' and ')}` : null;

    return [
        reachGrouping,
        {
            id: 'domain',
            label: 'Domain',
            key: ({ hostname }) => domainOf(hostname, zones),
            groups: [
                ...domains
                    .filter((domain) => domain !== OTHER && !domain.startsWith('.'))
                    .sort()
                    .map((key) => ({ key, label: key })),
                { key: OTHER, label: zones ? 'Other domains' : 'Reading the DNS zones…' },
                { key: '.lan', label: '.lan' },
                { key: '.home', label: '.home' },
                { key: '.internal', label: '.internal', collapsed: true },
            ],
            detail: ({ key }) => key === OTHER && other,
        },
        { id: 'proxy', label: 'Proxy', key: (host) => host.server.uuid, format, title: title('servers') },
        {
            id: 'project',
            label: 'Project',
            key: (host) => host.project?.uuid ?? OUTSIDE,
            groups: [{ key: OUTSIDE, label: 'Outside the hub' }],
            format,
            title: title('projects'),
        },
    ];
}
