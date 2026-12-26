import { router } from '@inertiajs/react';
import type { ReactNode } from 'react';

import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import SectionHeader from '@/components/ui/SectionHeader';
import type { ProjectService } from '@/types';

export interface DetectedDatabase {
    service: string;
    engine: string;
    database: string | null;
}

const columns: Column<DetectedDatabase>[] = [
    {
        id: 'service',
        label: 'Database',
        value: (row) => row.service,
        visibility: 'required',
        mono: true,
        sortable: true,
    },
    { id: 'engine', label: 'Engine', value: (row) => row.engine, mobile: 'secondary', sortable: true },
    {
        id: 'managed',
        label: 'Backups',
        value: (row) => row.database !== null,
        cell: (row) =>
            row.database ? (
                <span className="text-fg-muted">Dumped with the service</span>
            ) : (
                <span className="text-warning">Raw files only, not managed</span>
            ),
        mobile: 'secondary',
    },
];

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
                description="Once the file is saved, backups dump these instead of copying their raw files."
                actions={detected.length > 0 && addDatabaseMenu}
            />
            <DataList
                id="service-detected"
                label="Databases"
                noun={['database', 'databases']}
                rowId={(row) => row.service}
                columns={columns}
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
                            app, then backs it up with dumps.
                        </p>
                        <div className="flex justify-center">{addDatabaseMenu}</div>
                    </EmptyState>
                }
            />
        </section>
    );
}
