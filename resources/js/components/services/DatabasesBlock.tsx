import { router } from '@inertiajs/react';
import type { ReactNode } from 'react';

import Button from '@/components/ui/Button';
import EntityIcon from '@/components/ui/EntityIcon';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping, RowActions } from '@/components/ui/list/DataList';
import ListCard from '@/components/ui/list/ListCard';
import SectionHeader from '@/components/ui/SectionHeader';
import Time from '@/components/ui/Time';
import { showUpload } from '@/lib/backupUpload';
import { usePending } from '@/lib/pending';
import { download } from '@/lib/unsavedText';
import { cn } from '@/lib/utils';
import type { ProjectService } from '@/types';
import type { BackupPlan } from '@/types/backups';
import type { Display } from '@/types/look';

/** What becomes of a service's backups; `nowhere`: they are on, and there is no S3 destination. */
export type BackupState = 'off' | 'nowhere' | 'on';

/** A Compose service running an engine the hub knows. */
export interface DetectedDatabase {
    service: string;
    engine: string;
    brand: string;
    display: Display;
    image: string;
    container: string;
    /** Whether the engine writes a dump. */
    dump: boolean;
    /** How a backup of the service takes it along: `none` when no named volume holds its data. */
    backup: 'dumped' | 'volume' | 'raw' | 'none';
    /** The hub's record of it; null while it isn't managed. */
    database: string | null;
}

/** `18.1` of `docker.io/library/postgres:18.1`. */
const versionOf = (image: string) => /:([^:/@]+)(@.*)?$/.exec(image)?.[1] ?? '';

const backupLabels: Record<DetectedDatabase['backup'], string> = {
    dumped: 'Dumped with the service',
    volume: 'Copied with its volume',
    raw: 'Raw files only, not managed',
    none: 'Its data is not backed up',
};

/** What a backup of the service does for one database, and whether that needs a look. */
function care({ backup }: DetectedDatabase, backups: BackupState): { text: string; warns: boolean } {
    if (backups === 'off') {
        return { text: backup === 'raw' ? backupLabels.raw : 'Backups of this service are off', warns: false };
    }
    if (backups === 'nowhere' && backup !== 'none') return { text: 'Backups have nowhere to go', warns: true };
    return { text: backupLabels[backup], warns: backup === 'raw' || backup === 'none' };
}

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
        value: (row) => row.backup,
        filter: { kind: 'select', options: Object.entries(backupLabels).map(([value, label]) => ({ value, label })) },
        sortable: true,
    },
    { id: 'image', label: 'Image', value: (row) => row.image, filter: { kind: 'text' }, searchable: true },
];

const groupings: ListGrouping<DetectedDatabase>[] = [{ id: 'engine', label: 'Engine', key: (row) => row.engine }];

/** The databases a service's Compose file runs. There is no block for a service without one. */
export default function DatabasesBlock({
    service,
    detected,
    undeployed,
    backups,
    latest,
    hasStorage,
}: {
    service: ProjectService;
    detected: DetectedDatabase[];
    /** The Compose services only the saved file has. */
    undeployed: string[];
    backups: BackupState;
    /** The newest backup of the whole service. */
    latest: BackupPlan['latest'];
    /** There is an S3 destination an uploaded backup can go to. */
    hasStorage: boolean;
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
                    onSelect: () => download(dump),
                },
            ],
        };
    };

    return (
        <section className="space-y-3">
            <SectionHeader
                title="Databases"
                description={
                    latest && (
                        <>
                            The latest backup of the whole service is from{' '}
                            <Time value={latest.created_at} form="full" />. Downloaded, it holds the service&apos;s data
                            unencrypted, and not its variables.
                        </>
                    )
                }
                actions={
                    <>
                        {latest && (
                            <Button
                                type="button"
                                variant="ghost"
                                icon="download"
                                onClick={() => download(`/backups/${latest.uuid}/download`)}
                            >
                                Download the latest backup
                            </Button>
                        )}
                        <Button
                            type="button"
                            variant="ghost"
                            icon="upload"
                            reason={hasStorage ? null : 'Add an S3 destination first.'}
                            onClick={() => showUpload(service.uuid)}
                        >
                            Upload a backup
                        </Button>
                    </>
                }
            />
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
                renderCard={(row, buttons) => (
                    <DatabaseCard
                        row={row}
                        isNew={undeployed.includes(row.service)}
                        backups={backups}
                        actions={buttons}
                    />
                )}
                empty={null}
            />
        </section>
    );
}

export function DatabaseCard({
    row,
    isNew = false,
    backups,
    actions,
}: {
    row: DetectedDatabase;
    /** Only the saved file has it, so it doesn't exist yet. */
    isNew?: boolean;
    backups: BackupState;
    actions: ReactNode;
}) {
    const { text, warns } = isNew ? { text: 'After the next deploy', warns: false } : care(row, backups);

    return (
        <ListCard
            icon={<EntityIcon icon={row.display.icon} fallback={`brand:${row.brand}`} size={20} />}
            title={row.display.name || row.service}
            subtitle={`${row.engine} ${versionOf(row.image)}`}
            href={row.database && `/databases/${row.database}`}
            actions={actions}
            footer={<p className={cn('text-xs', warns ? 'text-warning' : 'text-fg-muted')}>{text}</p>}
        />
    );
}
