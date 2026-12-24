import { Link, router } from '@inertiajs/react';
import type { ReactNode } from 'react';

import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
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
        cell: (row) =>
            row.database ? (
                <Link href={`/databases/${row.database}`} className="tap text-accent-ink hover:underline">
                    {row.service}
                </Link>
            ) : (
                row.service
            ),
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
            <h2 className="text-base font-medium">Databases in this file</h2>
            <p className="max-w-prose text-sm text-fg-muted">
                Databases in the file are managed when you save it, so backups dump them consistently instead of copying
                raw files. The file itself is never changed behind your back.
            </p>
            <DataList
                id="service-detected"
                label="Databases"
                noun={['database', 'databases']}
                rowId={(row) => row.service}
                columns={columns}
                source={{ kind: 'client', rows: detected }}
                error={draftError}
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
                toolbar={addDatabaseMenu}
                empty={
                    <EmptyState icon="databases" title="This service runs no database">
                        Add one and the hub writes its Compose block, a password and the connection URL for your app,
                        then backs it up with dumps.
                    </EmptyState>
                }
            />
        </section>
    );
}
