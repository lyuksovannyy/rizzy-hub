import { router } from '@inertiajs/react';

import { usePending } from '@/components/network/usePending';
import {
    disconnectQuestion,
    disconnectUrl,
    isMoving,
    isOpen,
    limitQuestion,
    noteOf,
    shownState,
    shownStates,
} from '@/components/sso/connections';
import Cause from '@/components/ui/Cause';
import EmptyState from '@/components/ui/EmptyState';
import EntityName from '@/components/ui/EntityName';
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
        cell: (line) =>
            line.kind === 'app' ? (
                <EntityName
                    name={line.name}
                    look={line}
                    fallback={line.app ? `brand:${line.app}` : 'services'}
                    size={20}
                />
            ) : (
                <span className="flex items-center gap-1.5">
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
        cell: (line) => {
            const note = noteOf(line);
            return (
                <span className="block min-w-0">
                    <Status value={shownState(line)} />
                    {note && <Cause>{note}</Cause>}
                </span>
            );
        },
        filter: { kind: 'multi', options: shownStates.map((value) => ({ value, label: statusLabel(value) })) },
        sortable: true,
        sortValue: (line) => shownStates.indexOf(shownState(line)),
        searchable: (line) => noteOf(line) ?? '',
        searchLabel: 'problem',
        mobile: 'secondary',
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
        // The whole of what stands shortened under the state: behind Details on a phone, where nothing hovers.
        id: 'problem',
        label: 'Problem',
        value: noteOf,
        visibility: 'optIn',
    },
    {
        id: 'wired',
        label: 'Last connected',
        value: (line) => line.wired_at,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
    },
];

const groupings: ListGrouping<Connection>[] = [{ id: 'kind', label: 'Kind', key: (line) => line.kind, groups: kinds }];

/** Everything that signs in through Authentik, or could. */
export default function ConnectionList({ connections }: { connections: Connection[] }) {
    const [pending, during] = usePending();

    const actions = (line: Connection): RowActions => {
        const disconnect = disconnectUrl(line);
        const busy = isMoving(line) ? 'It is being connected right now.' : null;

        return {
            primary: {
                label: line.connected || line.state === 'failed' || isMoving(line) ? 'Reconnect' : 'Connect',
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
                    href: '/settings/accounts',
                },
                line.service !== null && {
                    label: 'Open the service',
                    icon: 'services',
                    href: `/services/${line.service}${line.kind === 'guard' ? '?tab=domains' : ''}`,
                },
                disconnect !== null && {
                    label: 'Disconnect',
                    icon: 'close',
                    danger: true,
                    reason: busy,
                    confirm: disconnectQuestion(line),
                    onSelect: () => router.delete(disconnect, during(line.target, 'removing')),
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
