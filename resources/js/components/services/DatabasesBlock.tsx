import { router } from '@inertiajs/react';
import type { ReactNode } from 'react';

import EntityIcon from '@/components/ui/EntityIcon';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping, RowActions } from '@/components/ui/list/DataList';
import ListCard from '@/components/ui/list/ListCard';
import SectionHeader from '@/components/ui/SectionHeader';
import { usePending } from '@/lib/pending';
import { cn } from '@/lib/utils';
import type { ProjectService } from '@/types';
import type { Display } from '@/types/look';

/** A Compose service running an engine the hub knows. */
export interface DetectedDatabase {
    service: string;
    engine: string;
    brand: string;
    display: Display;
    image: string;
    container: string;
    /** Whether the engine writes a dump. The others are copied with their volume. */
    dump: boolean;
    /** The hub's record of it; null while it isn't managed. */
    database: string | null;
}

/** `18.1` of `docker.io/library/postgres:18.1`. */
const versionOf = (image: string) => /:([^:/@]+)(@.*)?$/.exec(image)?.[1] ?? '';

const backups = {
    dumped: 'Dumped with the service',
    volume: 'Copied with its volume',
    raw: 'Raw files only, not managed',
};
/** How a backup of the service takes it along. */
const backupOf = ({ dump, database }: DetectedDatabase) => (!dump ? 'volume' : database ? 'dumped' : 'raw');

const columns: Column<DetectedDatabase>[] = [
    {
        id: 'service',
        label: 'Database',
        value: (row) => row.display.name || row.service,
        visibility: 'required',
        searchable: (row) => `${row.display.name ?? ''} ${row.container}`,
        sortable: true,
    },
    {
        id: 'engine',
        label: 'Engine',
        value: (row) => row.engine,
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
    },
    {
        id: 'managed',
        label: 'Backups',
        value: backupOf,
        filter: { kind: 'select', options: Object.entries(backups).map(([value, label]) => ({ value, label })) },
        sortable: true,
    },
    { id: 'image', label: 'Image', value: (row) => row.image, filter: { kind: 'text' }, searchable: true },
];

const groupings: ListGrouping<DetectedDatabase>[] = [{ id: 'engine', label: 'Engine', key: (row) => row.engine }];

/** The databases a service's Compose file runs. There is no block for a service without one. */
export default function DatabasesBlock({
    service,
    detected,
    backedUp,
}: {
    service: ProjectService;
    detected: DetectedDatabase[];
    /** Whether the service is backed up at all. */
    backedUp: boolean;
}) {
    const [pending, during] = usePending();
    if (detected.length === 0) return null;

    const actions = (row: DetectedDatabase): RowActions => {
        if (!row.database) {
            return {
                primary: {
                    label: 'Manage it',
                    onSelect: () =>
                        router.post(
                            `/services/${service.uuid}/databases`,
                            { name: row.service },
                            during(row.service, 'saving'),
                        ),
                },
            };
        }
        const dump = `/databases/${row.database}/dump`;
        return {
            menu: [
                row.dump && {
                    label: 'Download a dump',
                    icon: 'download',
                    hint: 'Made now, as a backup makes it',
                    onSelect: () => window.location.assign(dump),
                },
            ],
        };
    };

    return (
        <section className="space-y-3">
            <SectionHeader title="Databases" />
            <DataList
                id="service-databases"
                label="Databases"
                noun={['database', 'databases']}
                rowId={(row) => row.service}
                columns={columns}
                groupings={groupings}
                initial={{ sort: [{ id: 'service', desc: false }] }}
                source={{ kind: 'client', rows: detected }}
                views={['cards']}
                href={(row) => row.database && `/databases/${row.database}`}
                pending={(row) => pending[row.service] ?? null}
                actions={actions}
                cardPrimary
                renderCard={(row, buttons) => <DatabaseCard row={row} backedUp={backedUp} actions={buttons} />}
                empty={null}
            />
        </section>
    );
}

function DatabaseCard({ row, backedUp, actions }: { row: DetectedDatabase; backedUp: boolean; actions: ReactNode }) {
    const backup = backupOf(row);

    return (
        <ListCard
            icon={<EntityIcon icon={row.display.icon} fallback={`brand:${row.brand}`} size={20} />}
            title={row.display.name || row.service}
            subtitle={`${row.engine} ${versionOf(row.image)}`}
            href={row.database && `/databases/${row.database}`}
            actions={actions}
            footer={
                <p className={cn('text-xs', backedUp && backup === 'raw' ? 'text-warning' : 'text-fg-muted')}>
                    {backedUp || backup === 'raw' ? backups[backup] : 'Backups of this service are off'}
                </p>
            }
        />
    );
}
