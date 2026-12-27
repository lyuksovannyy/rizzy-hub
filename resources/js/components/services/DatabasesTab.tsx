import { router } from '@inertiajs/react';
import type { ReactNode } from 'react';

import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import SectionHeader from '@/components/ui/SectionHeader';
import type { ProjectService } from '@/types';

export interface DetectedDatabase {
    service: string;
    engine: string;
    image: string;
    container: string;
    /** Whether the engine writes a dump. The others are copied with their volume. */
    dump: boolean;
    database: string | null;
}

const columns: Column<DetectedDatabase>[] = [
    {
        id: 'service',
        label: 'Database',
        value: (row) => row.service,
        visibility: 'required',
        mono: true,
        searchable: true,
        sortable: true,
    },
    {
        id: 'engine',
        label: 'Engine',
        value: (row) => row.engine,
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
        mobile: 'secondary',
    },
    {
        id: 'managed',
        label: 'Backups',
        value: (row) => (row.dump ? (row.database ? 'dumped' : 'raw') : 'volume'),
        cell: (row) =>
            !row.dump ? (
                <span className="text-fg-muted">Copied with its volume</span>
            ) : row.database ? (
                <span className="text-fg-muted">Dumped with the service</span>
            ) : (
                <span className="text-warning">Raw files only, not managed</span>
            ),
        filter: {
            kind: 'select',
            options: [
                { value: 'dumped', label: 'Dumped with the service' },
                { value: 'volume', label: 'Copied with its volume' },
                { value: 'raw', label: 'Raw files only' },
            ],
        },
        sortable: true,
        mobile: 'secondary',
    },
    {
        id: 'image',
        label: 'Image',
        value: (row) => row.image,
        filter: { kind: 'text' },
        searchable: true,
        mono: true,
        visibility: 'optIn',
    },
    {
        id: 'container',
        label: 'Container',
        value: (row) => row.container,
        searchable: true,
        mono: true,
        visibility: 'optIn',
    },
];

const groupings: ListGrouping<DetectedDatabase>[] = [{ id: 'engine', label: 'Engine', key: (row) => row.engine }];

export default function DatabasesTab({
    service,
    detected,
    draftError,
    addDatabaseMenu,
}: {
    service: ProjectService;
    detected: DetectedDatabase[];
    draftError: string | null;
    addDatabaseMenu: ReactNode;
}) {
    return (
        <section className="space-y-3">
            <SectionHeader
                title="Databases in this file"
                description="Once the file is saved, backups dump the ones that can write a dump and copy the volume of the others."
                actions={detected.length > 0 && addDatabaseMenu}
            />
            <DataList
                id="service-detected"
                label="Databases"
                noun={['database', 'databases']}
                rowId={(row) => row.service}
                columns={columns}
                groupings={groupings}
                initial={{ sort: [{ id: 'service', desc: false }] }}
                source={{ kind: 'client', rows: detected }}
                error={draftError}
                href={(row) => row.database && `/databases/${row.database}`}
                actions={(row) =>
                    row.database
                        ? { primary: { label: 'Open', href: `/databases/${row.database}` } }
                        : {
                              primary: {
                                  label: 'Manage it',
                                  onSelect: () =>
                                      router.post(
                                          `/services/${service.uuid}/databases`,
                                          { name: row.service },
                                          { preserveScroll: true },
                                      ),
                              },
                          }
                }
                empty={
                    <EmptyState icon="databases" title="This service runs no database">
                        <p className="mb-4">
                            Add one and the hub writes its Compose block, a password and the connection URL for your
                            app, then backs it up with the service.
                        </p>
                        <div className="flex justify-center">{addDatabaseMenu}</div>
                    </EmptyState>
                }
            />
        </section>
    );
}
