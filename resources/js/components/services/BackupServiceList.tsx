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

const kinds = { service: 'Service', database: 'Database' };

const columns: Column<BackupServiceRow>[] = [
    {
        id: 'name',
        label: 'Name',
        value: ({ name }) => name,
        cell: (row) => (
            <span className="block min-w-0">
                <EntityName name={row.name} look={row} fallback={row.kind === 'database' ? 'databases' : 'services'} />
                {row.engine && <span className="block text-xs text-fg-muted">{row.engine} database</span>}
            </span>
        ),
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
                <>
                    <span className="in-[table]:hidden">Last good </span>
                    <Time value={report.last_good_at} />
                </>
            ) : (
                <span className="text-fg-muted">
                    None yet<span className="in-[table]:hidden">: no good backup</span>
                </span>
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
        cell: ({ project }) =>
            project && (
                <EntityName name={project.name} look={project} fallback="projects" href={`/projects/${project.uuid}`} />
            ),
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
    },
    {
        id: 'kind',
        label: 'Kind',
        value: ({ kind }) => kind,
        cell: ({ kind }) => kinds[kind],
        filter: { kind: 'multi', options: Object.entries(kinds).map(([value, label]) => ({ value, label })) },
        nowrap: true,
        visibility: 'optIn',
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

const groupingsFor = (services: BackupServiceRow[]): ListGrouping<BackupServiceRow>[] => [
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
    {
        id: 'kind',
        label: 'Kind',
        key: ({ kind }) => kind,
        groups: [
            { key: 'service', label: 'Services' },
            { key: 'database', label: 'Databases' },
        ],
    },
    {
        id: 'project',
        label: 'Project',
        key: ({ project }) => project?.name ?? '',
        title: ({ key, label }) => {
            const project = services.find(({ project }) => project?.name === key)?.project;
            return project ? <EntityName name={label} look={project} fallback="projects" /> : label;
        },
    },
];

const pageOf = ({ kind, uuid }: BackupServiceRow) =>
    kind === 'database' ? `/databases/${uuid}` : `/services/${uuid}?tab=backups`;

/** Every service and database with data of its own, and how well that is backed up. */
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
            label="Services and databases"
            noun={['entry', 'entries']}
            rowId={({ uuid }) => uuid}
            columns={columns}
            groupings={groupingsFor(services)}
            initial={{ group: 'care', sort: [{ id: 'standing', desc: false }] }}
            source={{ kind: 'client', rows: services }}
            href={pageOf}
            pending={({ uuid, backing_up }) => (backing_up ? 'backing_up' : (asked[uuid] ?? null))}
            actions={(row) => ({
                primary: {
                    label: 'Back up now',
                    icon: 'backups',
                    reason: !hasDestinations
                        ? 'Add an S3 destination first.'
                        : row.busy
                          ? 'Something is already running on it.'
                          : row.report.standing === 'unreadable'
                            ? row.report.reason
                            : null,
                    onSelect: () =>
                        router.post(`/${row.kind}s/${row.uuid}/backups`, {}, during(row.uuid, 'backing_up')),
                },
                menu: [{ label: 'Backup settings', icon: 'settings', href: pageOf(row) }],
            })}
            empty={
                <EmptyState icon="services" title="Nothing has data yet">
                    A service whose Compose file declares a named volume is listed here, and so is every database the
                    hub runs, backed up or not.
                </EmptyState>
            }
        />
    );
}
