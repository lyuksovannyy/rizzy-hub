import { router } from '@inertiajs/react';

import MachineName, { machineName } from '@/components/servers/MachineName';
import { StandingCell } from '@/components/services/BackupStanding';
import EmptyState from '@/components/ui/EmptyState';
import EntityName from '@/components/ui/EntityName';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import Time from '@/components/ui/Time';
import { clock, scheduleLabels, scheduleOptions, standingOptions, standings } from '@/lib/backups';
import { usePending } from '@/lib/pending';
import type { BackupServiceRow } from '@/types/backups';

const columns: Column<BackupServiceRow>[] = [
    {
        id: 'name',
        label: 'Service',
        value: ({ name }) => name,
        cell: (service) => <EntityName name={service.name} look={service} fallback="services" />,
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'standing',
        label: 'Backups',
        value: ({ report }) => report.standing,
        cell: ({ report }) => <StandingCell report={report} />,
        filter: { kind: 'multi', options: standingOptions },
        sortable: true,
        sortValue: ({ report }) => standings.indexOf(report.standing),
        mobile: 'secondary',
    },
    {
        id: 'last',
        label: 'Last good',
        value: ({ report }) => report.last_good_at,
        cell: ({ report }) =>
            report.last_good_at ? (
                <Time value={report.last_good_at} />
            ) : (
                <span className="text-fg-muted">None yet</span>
            ),
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
        mobile: 'secondary',
    },
    {
        id: 'next',
        label: 'Next',
        value: ({ report }) => report.next_at,
        cell: ({ report }) =>
            report.next_at ? <Time value={report.next_at} /> : <span className="text-fg-subtle">–</span>,
        sortable: true,
        nowrap: true,
    },
    {
        id: 'project',
        label: 'Project',
        value: ({ project }) => project?.name,
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
    },
    {
        id: 'server',
        label: 'Server',
        value: ({ server }) => machineName(server),
        cell: ({ server }) => <MachineName server={server} />,
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
        visibility: 'optIn',
    },
    {
        id: 'schedule',
        label: 'Schedule',
        value: ({ schedule }) => schedule,
        cell: ({ schedule, hour }) =>
            schedule === 'off' ? scheduleLabels.off : `${scheduleLabels[schedule]} at ${clock(hour)}`,
        filter: { kind: 'multi', options: scheduleOptions },
        nowrap: true,
        visibility: 'optIn',
    },
    {
        id: 'good',
        label: 'Good backups',
        value: ({ good }) => good,
        filter: { kind: 'number' },
        sortable: true,
        align: 'end',
        visibility: 'optIn',
    },
];

const groupings: ListGrouping<BackupServiceRow>[] = [
    {
        id: 'care',
        label: 'Needs attention',
        key: ({ needs_attention, report }) =>
            needs_attention ? 'attention' : ['protected', 'scheduled'].includes(report.standing) ? 'fine' : 'off',
        groups: [
            { key: 'attention', label: 'Needs attention' },
            { key: 'fine', label: 'Protected or scheduled' },
            { key: 'off', label: 'Off or not running', collapsed: true },
        ],
    },
    { id: 'project', label: 'Project', key: ({ project }) => project?.name ?? '' },
];

/** Every service with data of its own, and how well that is backed up. */
export default function BackupServiceList({
    services,
    hasDestinations,
}: {
    services: BackupServiceRow[];
    hasDestinations: boolean;
}) {
    const [asked, during] = usePending();

    return (
        <DataList
            id="backup-services"
            label="Services"
            noun={['service', 'services']}
            rowId={({ uuid }) => uuid}
            columns={columns}
            groupings={groupings}
            initial={{ group: 'care', sort: [{ id: 'standing', desc: false }] }}
            source={{ kind: 'client', rows: services }}
            href={({ uuid }) => `/services/${uuid}?tab=backups`}
            pending={({ uuid, backing_up }) => (backing_up ? 'backing_up' : (asked[uuid] ?? null))}
            actions={({ uuid, busy, report }) => ({
                primary: {
                    label: 'Back up now',
                    icon: 'backups',
                    reason: !hasDestinations
                        ? 'Add an S3 destination first.'
                        : busy
                          ? 'Something is already running on it.'
                          : report.standing === 'unreadable'
                            ? report.reason
                            : null,
                    onSelect: () => router.post(`/services/${uuid}/backups`, {}, during(uuid, 'backing_up')),
                },
                menu: [{ label: 'Backup settings', icon: 'settings', href: `/services/${uuid}?tab=backups` }],
            })}
            empty={
                <EmptyState icon="services" title="No service has data yet">
                    A service whose Compose file declares a named volume is listed here, backed up or not.
                </EmptyState>
            }
        />
    );
}
