import { router } from '@inertiajs/react';
import type { ReactNode } from 'react';

import Badge from '@/components/ui/Badge';
import Breakable from '@/components/ui/Breakable';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import Status, { statusLabel } from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { usePending } from '@/lib/pending';
import type { ServerRow } from '@/types/inventories';

export const runtimeLabel = { podman: 'Podman', docker: 'Docker' };

/** What needs a look comes first. */
const statuses = ['unreachable', 'needs-attention', 'new', 'ready'];
const statusOptions = statuses.map((value) => ({ value, label: statusLabel(value, 'server') }));

const roleOf = ({ wg_gateway, local }: ServerRow) => [
    ...(wg_gateway ? ['gateway'] : []),
    ...(local ? ['hub'] : []),
    ...(!wg_gateway && !local ? ['remote'] : []),
];
const sshAddress = ({ username, host, port }: ServerRow) => `${username}@${host}:${port}`;

const columns: Column<ServerRow>[] = [
    {
        id: 'name',
        label: 'Server',
        value: ({ name }) => name,
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'status',
        label: 'Status',
        value: ({ status }) => status,
        cell: ({ status }) => <Status value={status} kind="server" />,
        filter: { kind: 'multi', options: statusOptions },
        sortable: true,
        sortValue: ({ status }) => statuses.indexOf(status),
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'role',
        label: 'Role',
        value: roleOf,
        cell: (server) => (
            <span className="flex flex-wrap gap-1.5">
                {server.wg_gateway && <Badge tone="accent">Gateway</Badge>}
                {server.local && <Badge>This machine</Badge>}
                {!server.wg_gateway && !server.local && <span className="text-fg-muted">Remote</span>}
            </span>
        ),
        filter: {
            kind: 'multi',
            options: [
                { value: 'gateway', label: 'Gateway' },
                { value: 'hub', label: 'This machine' },
                { value: 'remote', label: 'Remote' },
            ],
        },
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'wireguard',
        label: 'WireGuard address',
        value: ({ wg_address }) => wg_address,
        searchable: true,
        sortable: true,
        mono: true,
        nowrap: true,
        mobile: 'secondary',
    },
    {
        id: 'runtime',
        label: 'Runtime',
        value: ({ runtime }) => runtime,
        filter: {
            kind: 'select',
            options: [
                { value: 'podman', label: runtimeLabel.podman },
                { value: 'docker', label: runtimeLabel.docker },
            ],
        },
        searchable: true,
        sortable: true,
        nowrap: true,
    },
    {
        id: 'checked',
        label: 'Last check',
        value: ({ checked_at }) => checked_at,
        // The reason stands here and not beside the status, which the default grouping hides.
        cell: ({ checked_at, status_detail }) =>
            checked_at ? (
                <span className="block space-y-1">
                    <span className="block whitespace-nowrap">
                        <Time value={checked_at} />
                    </span>
                    {status_detail && (
                        <span className="line-clamp-2 max-w-prose text-xs text-danger" title={status_detail}>
                            <Breakable>{status_detail}</Breakable>
                        </span>
                    )}
                </span>
            ) : (
                <span className="text-fg-muted">Never</span>
            ),
        filter: { kind: 'date' },
        sortable: true,
        mobile: 'secondary',
    },
    {
        id: 'ssh',
        label: 'SSH address',
        value: sshAddress,
        searchable: true,
        mono: true,
        visibility: 'optIn',
    },
    {
        id: 'hosted',
        label: 'Services and databases',
        value: ({ hosted }) => hosted,
        filter: { kind: 'number' },
        sortable: true,
        align: 'end',
        visibility: 'optIn',
    },
    {
        id: 'proxy',
        label: 'Reverse proxy',
        value: ({ proxy }) => proxy,
        filter: { kind: 'boolean' },
        visibility: 'optIn',
    },
    {
        id: 'endpoint',
        label: 'Gateway endpoint',
        value: ({ wg_gateway, wg_endpoint, host }) => (wg_gateway ? (wg_endpoint ?? host) : null),
        mono: true,
        visibility: 'optIn',
    },
    {
        id: 'added',
        label: 'Added',
        value: ({ created_at }) => created_at,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
        visibility: 'optIn',
    },
];

const groupings: ListGrouping<ServerRow>[] = [
    {
        id: 'status',
        label: 'Status',
        key: ({ status }) => status,
        groups: statusOptions.map(({ value, label }) => ({ key: value, label })),
        format: (key) => statusLabel(key, 'server'),
    },
    {
        id: 'runtime',
        label: 'Runtime',
        key: ({ runtime }) => runtime,
        groups: [
            { key: 'podman', label: runtimeLabel.podman },
            { key: 'docker', label: runtimeLabel.docker },
        ],
    },
];

/** Every machine the hub manages. */
export default function ServerList({ servers, empty }: { servers: ServerRow[]; empty: ReactNode }) {
    const [pending, during] = usePending();

    return (
        <DataList
            id="servers"
            label="Servers"
            noun={['server', 'servers']}
            rowId={({ uuid }) => uuid}
            columns={columns}
            groupings={groupings}
            initial={{ group: 'status', sort: [{ id: 'name', desc: false }] }}
            source={{ kind: 'client', rows: servers }}
            href={({ uuid }) => `/servers/${uuid}`}
            pending={({ uuid }) => pending[uuid] ?? null}
            actions={({ uuid, name, status, hosted, proxy }) => ({
                primary:
                    status === 'new'
                        ? { label: 'Set up', href: `/servers/${uuid}?tab=setup` }
                        : { label: 'Terminal', href: `/servers/${uuid}/terminal` },
                menu: [
                    {
                        label: 'Check server',
                        icon: 'activity',
                        hint: 'Read-only, over SSH',
                        onSelect: () => router.post(`/servers/${uuid}/checks`, {}, during(uuid, 'checking')),
                    },
                    { label: 'Containers', icon: 'containers', href: `/containers?server=${uuid}` },
                    {
                        label: 'Remove',
                        icon: 'delete',
                        danger: true,
                        confirm: removalQuestion(name),
                        reason:
                            hosted > 0
                                ? 'Remove its services and databases first.'
                                : proxy
                                  ? 'Remove its reverse proxy first.'
                                  : null,
                        onSelect: () => router.delete(`/servers/${uuid}`, during(uuid, 'removing')),
                    },
                ],
            })}
            empty={empty}
        />
    );
}

export const removalQuestion = (name: string) =>
    `Remove ${name} from the hub? Its keys are deleted, its WireGuard interface goes down and its address is given up.`;
