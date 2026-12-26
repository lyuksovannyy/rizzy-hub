import { router } from '@inertiajs/react';
import { useRef, useState } from 'react';
import type { ReactNode } from 'react';

import DeployedSnapshot from '@/components/history/DeployedSnapshot';
import OperationLog from '@/components/history/OperationLog';
import RollbackDialog from '@/components/history/RollbackDialog';
import { byDay, JobStatus, statusOptions, timing } from '@/components/history/cells';
import Badge from '@/components/ui/Badge';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping, RowAction, RowActions } from '@/components/ui/list/DataList';
import { statusLabel } from '@/components/ui/Status';
import { actionLabels, isActive, operationLabel, operationOf, optionsOf, triggerLabels } from '@/lib/history';
import { formatTime } from '@/lib/time';
import { cn } from '@/lib/utils';
import type { DeploymentRow, Paged, ProjectChoice } from '@/types/history';

const statuses = ['running', 'queued', 'waiting', 'failed', 'cancelled', 'succeeded'];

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
            {row.restores && (
                <span className="block text-xs font-normal text-fg-muted">
                    to the one of {formatTime(row.restores.created_at)}
                </span>
            )}
        </span>
    ),
    filter: { kind: 'multi', options: optionsOf(labels) },
    sortable: true,
    nowrap: true,
    mobile: 'secondary',
});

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
        filter: { kind: 'multi', options: optionsOf(triggerLabels, ['manual', 'push', 'hub', 'rollback']) },
        nowrap: true,
    },
    ...timing<DeploymentRow>('Started'),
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

function actionsOf(row: DeploymentRow, busy: string | null, onRollBack: (row: DeploymentRow) => void): RowActions {
    if (isActive(row.status)) {
        if (row.action !== 'deploy') return {};
        return {
            primary: {
                label: row.trigger === 'rollback' ? 'Cancel rollback' : 'Cancel deploy',
                reason: row.cancelling ? 'It stops once the step that runs now is done.' : null,
                onSelect: () =>
                    router.post(`/deployments/${row.uuid}/cancels`, {}, { preserveScroll: true, async: true }),
            },
        };
    }
    const menu: RowAction[] = row.has_snapshot
        ? [
              {
                  label: 'Load its settings',
                  hint: 'Its Compose file and variables, for the next deploy',
                  reason: busy,
                  confirm: `Load the settings ${row.service.name} was deployed with on ${formatTime(row.created_at)}? They replace its variables, and its Compose file unless that comes from Git. Settings that were never deployed are lost. Nothing changes in the containers until you deploy.`,
                  onSelect: () => router.post(`/deployments/${row.uuid}/settings`, {}, { preserveScroll: true }),
              },
          ]
        : [];
    if (!row.rollback) return { menu };

    const { reason } = row.rollback;
    const action = { label: 'Roll back to this', reason: reason ?? busy, onSelect: () => onRollBack(row) };
    // Old rows can hardly ever be returned to: they say why in their menu, not with a dead button each.
    return reason ? { menu: [action, ...menu] } : { primary: action, menu };
}

const byStatus: ListGrouping<DeploymentRow> = {
    id: 'status',
    label: 'Status',
    key: (row) => row.status,
    format: (key) => statusLabel(key, 'job'),
};

export const ofService = {
    columns: [
        { ...actionColumn(actionLabels), visibility: 'required', mobile: 'primary' } satisfies Column<DeploymentRow>,
        ...details,
    ],
    groupings: [byDay<DeploymentRow>(), byStatus],
};

export const ofEveryService = (projects: ProjectChoice[]) => ({
    columns: [
        {
            id: 'service',
            label: 'Service',
            value: (row) => row.service.name,
            visibility: 'required',
            searchable: true,
            sortable: true,
        } satisfies Column<DeploymentRow>,
        {
            id: 'project',
            label: 'Project',
            value: (row) => row.project.uuid,
            cell: (row) => (
                <span className="block max-w-48 truncate" title={row.project.name}>
                    {row.project.name}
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
                initial={{ sort: [{ id: 'created', desc: true }], group: projects ? 'day' : null }}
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
