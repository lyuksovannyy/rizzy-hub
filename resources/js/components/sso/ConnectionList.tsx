import { router } from '@inertiajs/react';

import { usePending } from '@/components/network/usePending';
import {
    disconnectQuestion,
    disconnectRequest,
    isMoving,
    isOpen,
    limitQuestion,
    noteOf,
    shownState,
    shownStates,
} from '@/components/sso/connections';
import EmptyState from '@/components/ui/EmptyState';
import Icon, { BrandIcon } from '@/components/ui/Icon';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping, RowActions } from '@/components/ui/list/DataList';
import Status, { statusLabel } from '@/components/ui/Status';
import type { Connection } from '@/types/sso';

const kindLabel: Record<Connection['kind'], string> = {
    panel: 'This hub',
    app: 'Apps',
    guard: 'Domains behind a sign-in',
};
const kinds = (Object.keys(kindLabel) as Connection['kind'][]).map((key) => ({ key, label: kindLabel[key] }));

const columns: Column<Connection>[] = [
    {
        id: 'target',
        label: 'Target',
        value: (line) => line.name,
        cell: (line) => (
            <span className="flex items-center gap-2.5">
                {line.kind === 'panel' ? (
                    <Icon name="home" size={20} className="shrink-0 text-fg-muted" />
                ) : line.app ? (
                    <BrandIcon name={line.app} size={20} className="shrink-0" />
                ) : (
                    <Icon name="proxy" size={20} className="shrink-0 text-fg-muted" />
                )}
                <span className="min-w-0 wrap-anywhere">{line.name}</span>
            </span>
        ),
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'state',
        label: 'State',
        value: shownState,
        cell: (line) => <Status value={shownState(line)} />,
        filter: { kind: 'multi', options: shownStates.map((value) => ({ value, label: statusLabel(value) })) },
        sortable: true,
        sortValue: (line) => shownStates.indexOf(shownState(line)),
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'group',
        label: 'Who may sign in',
        value: (line) => line.group,
        cell: (line) =>
            line.group ? (
                line.group_url ? (
                    <a
                        href={line.group_url}
                        target="_blank"
                        rel="noreferrer"
                        aria-label={`Group ${line.group}, opens in Authentik`}
                        className="font-mono text-xs wrap-anywhere text-accent-ink hover:underline"
                    >
                        {line.group}
                    </a>
                ) : (
                    <span className="font-mono text-xs wrap-anywhere">{line.group}</span>
                )
            ) : (
                <span className="text-fg-muted">{isOpen(line) ? 'Everyone in Authentik' : 'No group yet'}</span>
            ),
        searchable: true,
    },
    {
        id: 'wired',
        label: 'Connected',
        value: (line) => line.wired_at,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
    },
    {
        id: 'problem',
        label: 'Problem',
        value: noteOf,
        cell: (line) => {
            const note = noteOf(line);
            return note && <span className={line.state === 'failed' ? 'text-danger' : 'text-fg-muted'}>{note}</span>;
        },
        searchable: true,
        mobile: 'secondary',
    },
    {
        id: 'server',
        label: 'Server',
        value: (line) => line.server ?? 'This machine',
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
        visibility: 'optIn',
    },
];

const groupings: ListGrouping<Connection>[] = [
    { id: 'kind', label: 'Kind', key: (line) => line.kind, groups: kinds },
    {
        id: 'state',
        label: 'State',
        key: shownState,
        groups: shownStates.map((key) => ({ key, label: statusLabel(key) })),
    },
    { id: 'server', label: 'Server', key: (line) => line.server ?? 'This machine' },
];

/** Everything that signs in through Authentik, or could. */
export default function ConnectionList({ connections }: { connections: Connection[] }) {
    const [pending, during] = usePending();

    const actions = (line: Connection): RowActions => {
        const disconnect = disconnectRequest(line);
        const busy = isMoving(line) ? 'It is being connected right now.' : null;

        return {
            primary: {
                label: line.connected || line.state === 'failed' || isMoving(line) ? 'Connect again' : 'Connect',
                reason: busy ?? line.blocked,
                confirm: limitQuestion(line),
                onSelect: () =>
                    router.post(
                        `/sso/${line.authentik}/wirings`,
                        { target: line.target },
                        during(line.target, 'starting'),
                    ),
            },
            menu: [
                line.group_url !== null && {
                    label: 'Add people to its group',
                    icon: 'user',
                    hint: 'Opens the group in Authentik',
                    href: line.group_url,
                    external: true,
                },
                line.kind === 'panel' && {
                    label: 'Open sign-in settings',
                    icon: 'settings',
                    href: '/settings/sign-in',
                },
                line.service !== null && {
                    label: 'Open the service',
                    icon: 'services',
                    href: `/services/${line.service}${line.kind === 'guard' ? '?tab=domains' : ''}`,
                },
                disconnect && {
                    label: 'Disconnect',
                    icon: 'close',
                    danger: true,
                    reason: busy,
                    confirm: disconnectQuestion(line),
                    onSelect: () => {
                        const visit = during(line.target, 'removing');
                        if (disconnect.method === 'put') router.put(disconnect.url, { authentik: '' }, visit);
                        else router.delete(disconnect.url, visit);
                    },
                },
            ],
        };
    };

    return (
        <DataList
            id="sso"
            label="Connections"
            noun={['connection', 'connections']}
            rowId={(line) => line.target}
            columns={columns}
            groupings={groupings}
            initial={{ group: 'kind' }}
            source={{ kind: 'client', rows: connections }}
            href={(line) => (line.service ? `/services/${line.service}` : null)}
            pending={(line) => pending(line.target)}
            actions={actions}
            empty={<EmptyState icon="sso" title="Nothing to connect" />}
        />
    );
}
