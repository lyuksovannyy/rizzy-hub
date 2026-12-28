import { useMemo } from 'react';

import LiveStatus from '@/components/services/LiveStatus';
import { StandingCell } from '@/components/services/BackupStanding';
import MachineName, { machineName } from '@/components/servers/MachineName';
import type { IconFallback } from '@/components/ui/EntityIcon';
import EntityName from '@/components/ui/EntityName';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import SectionHeader from '@/components/ui/SectionHeader';
import { needsAttention, scheduleLabels, scheduleOptions, standingOptions, standings } from '@/lib/backups';
import { engineLabel, engineOptions } from '@/lib/engines';
import type { EngineChoice } from '@/lib/engines';
import { byUrgency, workloadStatusOptions } from '@/lib/workload';
import type { DatabaseRow } from '@/types/inventories';

const engineIcon = (known: EngineChoice[], key: string): IconFallback => {
    const brand = known.find((engine) => engine.key === key)?.brand;
    return brand ? `brand:${brand}` : 'databases';
};

const columnsFor = (known: EngineChoice[], isBackupTold: boolean): Column<DatabaseRow>[] => [
    {
        id: 'name',
        label: 'Database',
        value: ({ name }) => name,
        cell: ({ name, engine }) => <EntityName name={name} fallback={engineIcon(known, engine)} />,
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'status',
        label: 'Status',
        value: ({ status }) => status,
        cell: ({ status, seen }) => <LiveStatus status={status} seen={seen} />,
        filter: { kind: 'multi', options: workloadStatusOptions },
        sortable: true,
        sortValue: byUrgency,
        mobile: 'secondary',
    },
    {
        id: 'engine',
        label: 'Engine',
        value: ({ engine }) => engine,
        cell: ({ engine, version }) => `${engineLabel(known, engine)} ${version ?? ''}`,
        filter: { kind: 'multi', options: engineOptions(known) },
        searchable: ({ engine }) => engineLabel(known, engine),
        sortable: true,
        mobile: 'secondary',
    },
    {
        id: 'server',
        label: 'Server',
        value: ({ server }) => machineName(server),
        cell: ({ server }) => <MachineName server={server} />,
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
    },
    {
        id: 'backups',
        label: 'Backups',
        value: ({ backup }) => backup.standing,
        cell: ({ backup, backup_schedule }) => (
            <>
                <StandingCell report={backup} named />
                {/* A reason is worth more than how often. */}
                {!backup.reason && backup_schedule !== 'off' && (
                    <span className="block text-xs text-fg-muted">{scheduleLabels[backup_schedule]}</span>
                )}
            </>
        ),
        filter: { kind: 'multi', options: standingOptions },
        sortable: true,
        sortValue: ({ backup }) => standings.indexOf(backup.standing),
        // On a phone it takes a line of its own, so only while one of them needs a look.
        mobile: isBackupTold ? 'secondary' : 'detail',
    },
    {
        id: 'schedule',
        label: 'Backup schedule',
        value: ({ backup_schedule }) => backup_schedule,
        cell: ({ backup_schedule }) => scheduleLabels[backup_schedule],
        filter: { kind: 'multi', options: scheduleOptions },
        visibility: 'optIn',
    },
    {
        id: 'container',
        label: 'Container',
        value: ({ container }) => container,
        searchable: true,
        mono: true,
        visibility: 'optIn',
    },
    {
        id: 'created',
        label: 'Created',
        value: ({ created_at }) => created_at,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
        visibility: 'optIn',
    },
];

const groupingsFor = (known: EngineChoice[]): ListGrouping<DatabaseRow>[] => [
    {
        id: 'engine',
        label: 'Engine',
        key: ({ engine }) => engine,
        groups: engineOptions(known).map(({ value, label }) => ({ key: value, label })),
        // The column has the version too.
        hides: [],
    },
];

/** The databases the hub runs on their own in a project, outside any Compose file. */
export default function DatabaseList({ databases, engines }: { databases: DatabaseRow[]; engines: EngineChoice[] }) {
    const isBackupTold = databases.some(({ backup }) => needsAttention(backup.standing));
    const columns = useMemo(() => columnsFor(engines, isBackupTold), [engines, isBackupTold]);
    const groupings = useMemo(() => groupingsFor(engines), [engines]);
    const isMixed = new Set(databases.map(({ engine }) => engine)).size > 1;

    return (
        <section aria-labelledby="databases-title" className="space-y-3">
            <SectionHeader
                id="databases-title"
                title="Databases"
                description={
                    <>
                        Run by the hub on their own; every service in this project gets their <code>DB_*</code>{' '}
                        variables. New databases go inside a service&apos;s Compose file.
                    </>
                }
            />
            <DataList
                id="project-databases"
                label="Databases"
                noun={['database', 'databases']}
                rowId={({ uuid }) => uuid}
                columns={columns}
                groupings={groupings}
                initial={{ group: isMixed ? 'engine' : null, sort: [{ id: 'name', desc: false }] }}
                source={{ kind: 'client', rows: databases }}
                href={({ uuid }) => `/databases/${uuid}`}
                empty={null}
            />
        </section>
    );
}
