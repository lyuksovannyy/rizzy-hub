import { useRef } from 'react';
import type { ReactNode } from 'react';

import OperationLog from '@/components/history/OperationLog';
import { byDay, JobStatus, statusOptions, timing } from '@/components/history/cells';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import { statusLabel } from '@/components/ui/Status';
import { actionLabels, isActive, optionsOf, triggerLabels } from '@/lib/history';
import { formatTime } from '@/lib/time';
import type { DeploymentRow, Paged } from '@/types/history';

const statuses = ['running', 'queued', 'waiting', 'failed', 'succeeded'];

const action: Column<DeploymentRow> = {
    id: 'action',
    label: 'Action',
    value: (row) => row.action,
    filter: { kind: 'multi', options: optionsOf(actionLabels) },
    sortable: true,
    nowrap: true,
    mobile: 'secondary',
};

const details: Column<DeploymentRow>[] = [
    {
        id: 'status',
        label: 'Status',
        value: (row) => row.status,
        cell: (row) => <JobStatus status={row.status} reason={row.reason} />,
        filter: { kind: 'multi', options: statusOptions(statuses) },
        sortable: true,
        mobile: 'secondary',
    },
    {
        id: 'trigger',
        label: 'Started by',
        value: (row) => row.trigger,
        filter: { kind: 'multi', options: optionsOf(triggerLabels, ['manual', 'push', 'hub']) },
        nowrap: true,
    },
    ...timing<DeploymentRow>('Started'),
];

const byStatus: ListGrouping<DeploymentRow> = {
    id: 'status',
    label: 'Status',
    key: (row) => row.status,
    format: (key) => statusLabel(key, 'job'),
};

const ofService = {
    columns: [{ ...action, visibility: 'required', mobile: 'primary' } satisfies Column<DeploymentRow>, ...details],
    groupings: [byDay<DeploymentRow>(), byStatus],
};

const ofEveryService = (projects: string[]) => ({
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
            value: (row) => row.project.name,
            filter: { kind: 'multi', options: projects.map((name) => ({ value: name, label: name })) },
            searchable: true,
            sortable: true,
        } satisfies Column<DeploymentRow>,
        action,
        ...details.map((column) => (column.id === 'duration' ? { ...column, visibility: 'optIn' as const } : column)),
    ],
    groupings: [
        byDay<DeploymentRow>(),
        { id: 'project', label: 'Project', key: (row: DeploymentRow) => row.project.uuid },
        { id: 'service', label: 'Service', key: (row: DeploymentRow) => row.service.uuid },
        byStatus,
    ],
});

/** The history of one service, or with `projects` (their names, to filter by) of all of them. */
export default function DeploymentList({
    deployments,
    projects,
    empty,
}: {
    deployments: Paged<DeploymentRow>;
    projects?: string[];
    empty: ReactNode;
}) {
    const { columns, groupings } = projects ? ofEveryService(projects) : ofService;
    // On a service's page a running deployment starts open, and stays open once it is done.
    const seenRunning = useRef(new Set<string>());
    if (!projects) deployments.rows.forEach((row) => isActive(row.status) && seenRunning.current.add(row.uuid));

    return (
        <DataList
            id="deployments"
            label="Deployments"
            noun={['deployment', 'deployments']}
            rowId={(row) => row.uuid}
            columns={columns}
            groupings={groupings}
            initial={{ sort: [{ id: 'created', desc: true }], group: projects ? 'day' : null }}
            source={{ kind: 'server', only: ['deployments'], ...deployments }}
            href={projects ? (row) => `/services/${row.service.uuid}?tab=deployments` : undefined}
            expand={(row) => (
                <div className="space-y-2 py-1">
                    {row.reason && <p className="text-sm wrap-anywhere text-danger">{row.reason}</p>}
                    <OperationLog
                        url={`/deployments/${row.uuid}/log`}
                        label={`${actionLabels[row.action] ?? row.action}, ${formatTime(row.created_at)}`}
                        status={row.status}
                    />
                </div>
            )}
            openInitially={(row) => seenRunning.current.has(row.uuid)}
            empty={empty}
        />
    );
}
