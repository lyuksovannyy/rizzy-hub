import { router } from '@inertiajs/react';
import { useRef, useState } from 'react';
import type { ReactNode } from 'react';

import DeployedSnapshot from '@/components/history/DeployedSnapshot';
import OperationLog from '@/components/history/OperationLog';
import RollbackDialog, { canReturnTo } from '@/components/history/RollbackDialog';
import { byDay, JobStatus, Moment, statusOptions, timing } from '@/components/history/cells';
import Badge from '@/components/ui/Badge';
import EntityIcon from '@/components/ui/EntityIcon';
import EntityName from '@/components/ui/EntityName';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping, RowActions } from '@/components/ui/list/DataList';
import { statusLabel } from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import {
    actionLabels,
    isActive,
    operationLabel,
    operationOf,
    optionsOf,
    triggerLabels,
    versionOf,
} from '@/lib/history';
import { colorClass } from '@/lib/entityIcon';
import { formatTime } from '@/lib/time';
import { cn } from '@/lib/utils';
import type { DeploymentRow, Paged, ProjectChoice } from '@/types/history';

const statuses = ['running', 'queued', 'waiting', 'failed', 'cancelled', 'succeeded'];

function Restored({ row }: { row: DeploymentRow }) {
    return (
        row.restores && (
            <span className="block text-xs font-normal text-fg-muted">
                to the one of <Time value={row.restores.created_at} form="full" />
            </span>
        )
    );
}

const actionColumn = (labels: Record<string, string>): Column<DeploymentRow> => ({
    id: 'action',
    label: 'Action',
    value: operationOf,
    cell: (row) => (
        <span className="block">
            <span className="flex items-center gap-x-2">
                {operationLabel(row, labels)}
                {row.current && <Badge tone="success">Current</Badge>}
            </span>
            <Restored row={row} />
        </span>
    ),
    filter: { kind: 'multi', options: optionsOf(labels) },
    sortable: true,
    nowrap: true,
    mobile: 'secondary',
});

/** A rollback says so by its group and by what it returned to. */
const startedBy = ({ trigger }: DeploymentRow) => (trigger && trigger !== 'rollback' ? triggerLabels[trigger] : null);

const [started, took] = timing<DeploymentRow>('Started');

const details: Column<DeploymentRow>[] = [
    {
        id: 'status',
        label: 'Status',
        value: (row) => row.status,
        cell: (row) => (
            <JobStatus
                status={row.cancelling && isActive(row.status) ? 'cancelling' : row.status}
                reason={row.reason}
            />
        ),
        filter: { kind: 'multi', options: statusOptions(statuses) },
        searchable: (row) => row.reason ?? '',
        searchLabel: 'error',
        sortable: true,
        mobile: 'secondary',
    },
    {
        id: 'trigger',
        label: 'Started by',
        value: (row) => row.trigger,
        filter: {
            kind: 'multi',
            options: optionsOf(triggerLabels, ['manual', 'push', 'update', 'hub', 'restore', 'rollback']),
        },
        nowrap: true,
    },
    started,
    took,
    {
        id: 'commit',
        label: 'Commit',
        value: (row) => row.commit?.slice(0, 12),
        searchable: (row) => row.commit ?? '',
        mono: true,
        nowrap: true,
        visibility: 'optIn',
    },
];

export function actionsOf(
    row: DeploymentRow,
    busy: string | null,
    onRollBack: (row: DeploymentRow) => void,
): RowActions {
    if (isActive(row.status)) {
        if (row.action !== 'deploy' || row.past_cancelling) return {};
        return {
            primary: {
                label: row.trigger === 'rollback' ? 'Cancel rollback' : 'Cancel deploy',
                reason: row.cancelling
                    ? 'It stops after the command that runs now, or once its machine lets it.'
                    : null,
                onSelect: () =>
                    router.post(`/deployments/${row.uuid}/cancels`, {}, { preserveScroll: true, async: true }),
            },
        };
    }
    const open = { reason: busy, onSelect: () => onRollBack(row) };
    if (canReturnTo(row)) return { primary: { ...open, label: 'Roll back to this' } };

    // The dialog says why it can't be returned to. Without a snapshot there is nothing to offer at all.
    return row.has_snapshot
        ? { menu: [{ ...open, label: 'Bring back its settings', hint: 'Its Compose file and variables' }] }
        : {};
}

const byStatus: ListGrouping<DeploymentRow> = {
    id: 'status',
    label: 'Status',
    key: (row) => row.status,
    format: (key) => statusLabel(key, 'job'),
};

/** What goes on now leads, whatever it is: grouped with its kind it could be pages away. */
const byAction: ListGrouping<DeploymentRow> = {
    id: 'action',
    label: 'Action',
    key: (row) => (isActive(row.status) ? 'active' : operationOf(row)),
    groups: [
        { key: 'active', label: 'In progress' },
        { key: 'deploy', label: 'Deploys' },
        { key: 'rollback', label: 'Rollbacks' },
        { key: 'restore', label: 'Restores' },
        { key: 'stop', label: 'Stops' },
        { key: 'remove', label: 'Removals' },
    ],
};

export const ofService = {
    columns: [
        // It names the row, because the default grouping already says what was done.
        {
            ...started,
            cell: (row) => (
                <Moment
                    at={row.created_at}
                    before={isActive(row.status) ? `${operationLabel(row)}, ` : undefined}
                    after={row.current && <Badge tone="success">Current</Badge>}
                >
                    {versionOf(row) && (
                        <>
                            {' · '}
                            <span
                                className="inline-block max-w-56 truncate align-bottom font-mono"
                                title={versionOf(row) ?? undefined}
                            >
                                {versionOf(row)}
                            </span>
                        </>
                    )}
                    {startedBy(row) && ` · ${startedBy(row)}`}
                    {row.restores && (
                        <>
                            {' · to the one of '}
                            <Time value={row.restores.created_at} form="full" />
                        </>
                    )}
                </Moment>
            ),
            name: (row) => [formatTime(row.created_at), versionOf(row), startedBy(row)].filter(Boolean).join(', '),
            visibility: 'required',
            mobile: 'primary',
        } satisfies Column<DeploymentRow>,
        { ...actionColumn(actionLabels), cell: (row) => operationLabel(row) } satisfies Column<DeploymentRow>,
        ...details.filter((column) => column !== started),
    ],
    groupings: [byAction, byDay<DeploymentRow>(), byStatus],
};

export const ofEveryService = (projects: ProjectChoice[]) => ({
    columns: [
        {
            id: 'service',
            label: 'Service',
            value: (row) => row.service.name,
            cell: ({ service }) => <EntityName name={service.name} look={service} fallback="services" />,
            visibility: 'required',
            searchable: true,
            sortable: true,
        } satisfies Column<DeploymentRow>,
        {
            id: 'project',
            label: 'Project',
            value: (row) => row.project.uuid,
            cell: (row) => (
                <span className="flex max-w-48 items-center gap-1.5" title={row.project.name}>
                    <EntityIcon icon={row.project.icon} color={row.project.color} fallback="projects" />
                    <span className={cn('truncate', row.project.color && colorClass[row.project.color])}>
                        {row.project.name}
                    </span>
                </span>
            ),
            nowrap: true,
            filter: { kind: 'multi', options: projects.map(({ uuid, name }) => ({ value: uuid, label: name })) },
            searchable: true,
            sortable: true,
        } satisfies Column<DeploymentRow>,
        // A removal that succeeds takes the service and these rows with it.
        actionColumn({ ...actionLabels, remove: 'Remove (not completed)' }),
        // Without these two, the cause of a failure fits beside the names.
        ...details.map((column) =>
            ['duration', 'trigger'].includes(column.id) ? { ...column, visibility: 'optIn' as const } : column,
        ),
    ],
    groupings: [
        byDay<DeploymentRow>(),
        { id: 'project', label: 'Project', key: (row: DeploymentRow) => row.project.uuid },
        { id: 'service', label: 'Service', key: (row: DeploymentRow) => row.service.uuid },
        byStatus,
    ],
});

/** The history of one service, or with `projects` (the ones to filter by) of all of them. */
export default function DeploymentList({
    deployments,
    projects,
    busy = null,
    empty,
}: {
    deployments: Paged<DeploymentRow>;
    projects?: ProjectChoice[];
    /** Why nothing can be started on the service right now. */
    busy?: string | null;
    empty: ReactNode;
}) {
    const [returningTo, setReturningTo] = useState<DeploymentRow | null>(null);
    const { columns, groupings } = projects ? ofEveryService(projects) : ofService;
    // On a service's page a running deployment starts open, and stays open once it is done.
    const seenRunning = useRef(new Set<string>());
    if (!projects) deployments.rows.forEach((row) => isActive(row.status) && seenRunning.current.add(row.uuid));

    return (
        <>
            <DataList
                id={projects ? 'deployments' : 'service-deployments'}
                label="Deployments"
                noun={['deployment', 'deployments']}
                rowId={(row) => row.uuid}
                columns={columns}
                groupings={groupings}
                initial={{ sort: [{ id: 'created', desc: true }], group: projects ? 'day' : 'action' }}
                source={{ kind: 'server', only: ['deployments'], ...deployments }}
                href={projects ? (row) => `/services/${row.service.uuid}?tab=deployments` : undefined}
                actions={(row) => actionsOf(row, busy, setReturningTo)}
                expand={(row) => (
                    <div className="space-y-2 py-1">
                        {row.reason && (
                            <p
                                className={cn(
                                    'text-sm wrap-anywhere',
                                    row.status === 'failed' ? 'text-danger' : 'text-fg-muted',
                                )}
                            >
                                {row.reason}
                            </p>
                        )}
                        <OperationLog
                            url={`/deployments/${row.uuid}/log`}
                            label={`${operationLabel(row)}, ${formatTime(row.created_at)}`}
                            status={row.status}
                            openedItself={seenRunning.current.has(row.uuid)}
                        />
                        {row.has_snapshot && <DeployedSnapshot url={`/deployments/${row.uuid}/snapshot`} />}
                    </div>
                )}
                openInitially={(row) => seenRunning.current.has(row.uuid)}
                empty={empty}
            />
            <RollbackDialog to={returningTo} busy={busy} onClose={() => setReturningTo(null)} />
        </>
    );
}
