import { router } from '@inertiajs/react';

import { backupColumns, byDay, isRestorable, Moment } from '@/components/history/cells';
import OperationLog from '@/components/history/OperationLog';
import { notReady } from '@/components/servers/readiness';
import BackupPlanForm from '@/components/services/BackupPlanForm';
import type { PlanForm } from '@/components/services/BackupPlanForm';
import BackupStanding from '@/components/services/BackupStanding';
import RestoreDialog from '@/components/services/RestoreDialog';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import Reason from '@/components/ui/Reason';
import Status from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import SectionHeader from '@/components/ui/SectionHeader';
import { isUnderWay, showUpload, useBackupUpload } from '@/lib/backupUpload';
import type { BackupUpload } from '@/lib/backupUpload';
import { shortAddress } from '@/lib/gitSource';
import { usePending } from '@/lib/pending';
import { formatTime } from '@/lib/time';
import { download } from '@/lib/unsavedText';
import { cn } from '@/lib/utils';
import type { Project, ProjectService, Server } from '@/types';
import type { BackupPlan } from '@/types/backups';
import type { BackupRow, Paged, WaitsFor } from '@/types/history';

const groupings = [byDay<BackupRow>()];
const copies = (backup: BackupRow) => ({
    held: backup.copies.filter((copy) => copy.status === 'succeeded').map((copy) => copy.destination),
    of: backup.copies.length,
    down: backup.left.length,
});

/** An uploaded backup is as old as its data, whenever it was brought. */
const made = (backup: BackupRow) => (
    <Moment at={backup.created_at}>
        {backup.from && (
            <>
                {' · data of '}
                {backup.from.service} from <Time value={backup.from.created_at} form="date" />
            </>
        )}
    </Moment>
);
/** What a backup is tied to, in a few words; the open row has all of it. */
const belongs: Column<BackupRow> = {
    id: 'belongs',
    label: 'Belongs to',
    value: (row) => tiedTo(row),
    cell: (row) => {
        if (!row.belongs?.compose) return <span className="text-fg-muted">Unknown</span>;
        const { repository, is_saved_file } = row.belongs;
        return repository ? (
            <span className="font-mono text-xs">
                <Breakable>{`${shortAddress(repository.url)}, ${repository.path}`}</Breakable>
            </span>
        ) : (
            <span>{is_saved_file ? 'The saved Compose file' : 'Another Compose file'}</span>
        );
    },
};

const doing: Partial<Record<BackupUpload['phase'], string>> = {
    checking: 'Checking',
    asking: 'Waiting for your decision on',
};
const columnsFor = (destinations: string[]): Column<BackupRow>[] => {
    const [created, status, ...others] = backupColumns<BackupRow>(
        destinations,
        copies,
        ['missing'],
        ['schedule', 'manual', 'upload'],
    );

    return [{ ...created, cell: made }, status, belongs, ...others];
};

export default function BackupsTab({
    service,
    project,
    plan,
    form,
    backups,
    destinations,
    timezone,
    server,
    servers,
    busy,
    waitsFor,
    hasDraft,
    restoring: asked,
    onRestore,
}: {
    service: ProjectService;
    project: Project;
    plan: BackupPlan;
    /** What was changed on the form below and not saved, which outlives a look at another tab. */
    form: PlanForm;
    backups: Paged<BackupRow>;
    /** The names of the S3 destinations. */
    destinations: string[];
    timezone: string;
    server: Server | null;
    servers: Server[];
    busy: string | null;
    /** The service's machine, when a deploy can't end because of it. Only another one can have it then. */
    waitsFor: WaitsFor | null;
    /** Its Compose file or environment has a draft, which a restore doesn't deploy. */
    hasDraft: boolean;
    /** The backup whose restore is open, which an upload that ended can ask for from any tab. */
    restoring: string | null;
    onRestore: (backup: string | null) => void;
}) {
    // An uploaded one that a filter hides, or whose row isn't there yet, can still be restored.
    const restoring =
        asked === null
            ? null
            : (backups.rows.find(({ uuid }) => uuid === asked) ?? {
                  uuid: asked,
                  created_at: new Date().toISOString(),
                  from: null,
                  belongs: null,
              });
    const [pending, during] = usePending();
    const { upload } = useBackupUpload();
    const uploading = upload?.service === service.uuid && isUnderWay(upload) ? upload : null;
    const none = destinations.length === 0;
    const own = server?.uuid ?? 'local';
    const stuck = waitsFor && (waitsFor.refusal ? 'refuses to end a deploy' : 'does not answer');
    const places = [{ uuid: 'local', name: 'This machine', status: 'ready' }, ...servers].map(
        ({ uuid, name, status }) => {
            // The service's own server stays open whatever its last check said, or the dialog would
            // start on a choice nobody can send.
            const problem = uuid !== own ? notReady(status) : stuck;
            return { value: uuid, label: problem ? `${name}, ${problem}` : name, disabled: problem !== null };
        },
    );
    const start = places.find(({ value, disabled }) => value === own && !disabled) ?? places.find((p) => !p.disabled);
    const unrestorable = !waitsFor
        ? busy
        : start
          ? null
          : `There is no other machine to restore on, and ${waitsFor.machine} ${stuck}.`;
    const blocked = none ? 'Add an S3 destination first.' : plan.nothing;

    return (
        <>
            <BackupStanding report={plan.report} />

            <section className="space-y-3">
                <SectionHeader title="Schedule" />
                <BackupPlanForm
                    service={service}
                    project={project}
                    plan={plan}
                    form={form}
                    timezone={timezone}
                    noStorage={none}
                />
            </section>

            <section className="space-y-3">
                <SectionHeader
                    title="Backups"
                    actions={
                        <>
                            <Button
                                type="button"
                                variant="ghost"
                                icon="upload"
                                reason={none ? 'Add an S3 destination first.' : null}
                                onClick={() => showUpload(service.uuid)}
                            >
                                Upload a backup
                            </Button>
                            <Button
                                variant="ghost"
                                icon="backups"
                                reason={busy ?? blocked}
                                onClick={() =>
                                    router.post(`/services/${service.uuid}/backups`, {}, { preserveScroll: true })
                                }
                            >
                                Back up now
                            </Button>
                        </>
                    }
                />
                {/* Having no destination is said beside the switch above. */}
                {!none && <Reason>{blocked}</Reason>}
                {uploading && (
                    <div className="card flex flex-wrap items-center gap-x-4 gap-y-2 py-3 text-sm">
                        <p className="min-w-0 flex-1 basis-56 wrap-anywhere">
                            {doing[uploading.phase] ?? 'Uploading'}{' '}
                            <span className="font-mono text-xs">{uploading.name}</span>
                            {uploading.phase !== 'checking' && (
                                <span className="text-fg-muted tabular-nums">
                                    {' '}
                                    {Math.floor((uploading.received / uploading.size) * 100)}%
                                </span>
                            )}
                        </p>
                        <Button type="button" variant="ghost" size="sm" onClick={() => showUpload(service.uuid)}>
                            {uploading.phase === 'asking' ? 'Decide' : 'Show the upload'}
                        </Button>
                    </div>
                )}
                <DataList
                    id="service-backups"
                    label="Backups"
                    noun={['backup', 'backups']}
                    rowId={(backup) => backup.uuid}
                    columns={columnsFor(destinations)}
                    groupings={groupings}
                    initial={{ sort: [{ id: 'created', desc: true }] }}
                    source={{ kind: 'server', only: ['backups'], ...backups }}
                    actions={(backup) => ({
                        primary: isRestorable(backup.status)
                            ? { label: 'Restore', reason: unrestorable, onSelect: () => onRestore(backup.uuid) }
                            : backup.can_store_again
                              ? {
                                    label: 'Try again',
                                    onSelect: () =>
                                        router.post(`/backups/${backup.uuid}/retries`, {}, { preserveScroll: true }),
                                }
                              : null,
                        menu: [
                            isRestorable(backup.status) && {
                                label: 'Download',
                                icon: 'download',
                                hint: 'The data in it is not encrypted',
                                onSelect: () => download(`/backups/${backup.uuid}/download`),
                            },
                            ...(isRestorable(backup.status) ? backup.dumps : []).map((file) => ({
                                label: `Download ${file}`,
                                icon: 'databases' as const,
                                onSelect: () => download(`/backups/${backup.uuid}/dumps/${encodeURIComponent(file)}`),
                            })),
                            {
                                label: 'Delete',
                                icon: 'delete',
                                danger: true,
                                confirm: `Delete the backup of ${formatTime(backup.created_at)}? It is deleted from every storage, and its data can't be brought back.`,
                                reason: ['queued', 'running'].includes(backup.status) ? 'It has not ended yet.' : null,
                                onSelect: () =>
                                    router.delete(`/backups/${backup.uuid}`, during(backup.uuid, 'deleting')),
                            },
                        ],
                    })}
                    pending={(backup) => pending[backup.uuid] ?? null}
                    expand={(backup) => <BackupDetails backup={backup} />}
                    empty={
                        <EmptyState icon="backups" title="No backups yet">
                            {none
                                ? 'They need an S3 destination to go to.'
                                : plan.enabled
                                  ? 'The first one is made on the schedule above, or now.'
                                  : 'They are off for this service. Turn them on above, or make one now.'}
                        </EmptyState>
                    }
                />
            </section>

            <RestoreDialog
                service={service}
                backup={restoring}
                places={places}
                start={start?.value}
                reason={unrestorable}
                hasDraft={hasDraft}
                onClose={() => onRestore(null)}
            />
        </>
    );
}

const tiedTo = ({ belongs }: BackupRow) =>
    belongs?.repository
        ? `${shortAddress(belongs.repository.url)}, ${belongs.repository.path}`
        : (belongs?.compose ?? null);

/** Which service, Compose file or repository it was made of: what a restore compares it by. */
function BelongsTo({ backup: { belongs } }: { backup: BackupRow }) {
    if (!belongs?.compose) {
        return (
            <p className="text-fg-muted">
                It is from before the hub kept which Compose file or repository a backup belongs to.
            </p>
        );
    }
    const { service, project, repository, compose, is_saved_file } = belongs;

    return (
        <dl className="grid gap-x-6 gap-y-1 sm:grid-cols-[auto_minmax(0,1fr)]">
            <dt className="text-fg-muted">Belongs to</dt>
            <dd className="wrap-anywhere">
                {service} in {project}
            </dd>
            {repository && (
                <>
                    <dt className="text-fg-muted max-sm:mt-1">Repository</dt>
                    <dd className="font-mono text-xs/5">
                        <Breakable>{shortAddress(repository.url)}</Breakable>
                        <span className="font-sans text-fg-muted">
                            , <span className="font-mono">{repository.path}</span> on{' '}
                            <span className="font-mono">{repository.branch}</span>
                            {repository.commit && (
                                <>
                                    {' '}
                                    at <span className="font-mono">{repository.commit.slice(0, 12)}</span>
                                </>
                            )}
                        </span>
                    </dd>
                </>
            )}
            <dt className="text-fg-muted max-sm:mt-1">Compose file</dt>
            <dd>
                {is_saved_file ? 'The one that is saved now' : 'Another version than the saved one'}
                <span className="text-fg-muted">
                    , mark <span className="font-mono text-xs">{compose}</span>
                </span>
            </dd>
        </dl>
    );
}

function BackupDetails({ backup }: { backup: BackupRow }) {
    const contents = [...backup.volumes, ...backup.dumps.map((file) => `dump: ${file}`)];

    return (
        <div className="space-y-3 py-1 text-sm">
            {backup.reason && (
                <p className={cn('wrap-anywhere', backup.status === 'partial' ? 'text-warning' : 'text-danger')}>
                    {backup.reason}
                </p>
            )}
            {backup.copies.length > 0 && (
                <ul className="space-y-1">
                    {backup.copies.map((copy) => (
                        <li key={copy.destination} className="flex flex-wrap items-baseline gap-x-3">
                            <span className="font-medium wrap-anywhere">{copy.destination}</span>
                            <Status value={copy.status} kind="job" />
                            {copy.detail && <span className="wrap-anywhere text-fg-muted">{copy.detail}</span>}
                        </li>
                    ))}
                </ul>
            )}
            <BelongsTo backup={backup} />
            {contents.length > 0 && (
                <p className="font-mono text-xs text-fg-muted">
                    <Breakable>{contents.join(', ')}</Breakable>
                </p>
            )}
            {isRestorable(backup.status) && (
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
                    <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        icon="download"
                        onClick={() => download(`/backups/${backup.uuid}/download`)}
                    >
                        Download
                    </Button>
                    <p className="min-w-0 flex-1 basis-64 text-xs text-fg-muted">
                        It holds the service&apos;s data unencrypted. Its variables are not in it: copy them separately
                        if you move to another hub.
                    </p>
                </div>
            )}
            <OperationLog
                url={`/backups/${backup.uuid}/log`}
                label={`Backup, ${formatTime(backup.created_at)}`}
                status={backup.status}
            />
        </div>
    );
}
