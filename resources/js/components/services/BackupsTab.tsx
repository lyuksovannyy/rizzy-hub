import { Link, router } from '@inertiajs/react';

import BackupScheduleForm from '@/components/BackupScheduleForm';
import ConfirmForm from '@/components/ConfirmForm';
import StatusDot, { statusLabel } from '@/components/StatusDot';
import Button from '@/components/ui/Button';
import Pagination, { usePagination } from '@/components/ui/Pagination';
import Reason from '@/components/ui/Reason';
import Time from '@/components/ui/Time';
import type { Backup, ProjectService, Server } from '@/types';

export default function BackupsTab({
    service,
    backups,
    destinations,
    timezone,
    server,
    servers,
    hasVolumes,
    busy,
}: {
    service: ProjectService;
    backups: Backup[];
    destinations: number;
    timezone: string;
    server: Server | null;
    servers: Server[];
    hasVolumes: boolean;
    busy: string | null;
}) {
    const blocked =
        destinations === 0 ? 'Add an S3 destination first.' : !hasVolumes ? 'No named volumes to back up.' : null;
    const page = usePagination(backups, 'service-backups');

    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-center gap-2">
                <h2 className="font-medium">Backups</h2>
                <Button
                    className="ml-auto"
                    reason={busy ?? blocked}
                    onClick={() => router.post(`/services/${service.uuid}/backups`, {}, { preserveScroll: true })}
                >
                    Back up now
                </Button>
            </div>
            {/* No S3 destination has its own warning below. */}
            {destinations > 0 && <Reason>{blocked}</Reason>}
            {destinations === 0 && (
                <p className="text-sm text-warning">
                    Backups need an S3 destination.{' '}
                    <Link href="/s3" className="underline">
                        Configure one
                    </Link>{' '}
                    to turn them on.
                </p>
            )}
            {destinations === 1 && (
                <p className="text-xs text-fg-subtle">
                    Only one destination: if it is lost, so are the backups. A second one gets a copy automatically.
                </p>
            )}

            <BackupScheduleForm
                action={`/services/${service.uuid}/backup-schedule`}
                schedule={service.backup_schedule}
                keep={service.backup_keep}
                hour={service.backup_hour}
                timezone={timezone}
            >
                Running containers stop while their volumes are copied, then start again; uploads happen after that.
                Older backups beyond the number kept are deleted from every destination.
            </BackupScheduleForm>

            {backups.length === 0 && <p className="text-sm text-fg-subtle">No backups yet.</p>}
            {page.items.map((backup) => (
                <details key={backup.uuid} className="border-t border-line pt-2 text-sm">
                    <summary className="flex cursor-pointer flex-wrap items-center gap-3">
                        <StatusDot status={backup.status === 'running' ? 'deploying' : backup.status} />
                        <Time value={backup.created_at} className="text-fg" />
                        <span className="text-fg-subtle">{backup.trigger}</span>
                        {backup.status === 'succeeded' ? (
                            <span className="text-fg-subtle">{backup.size}</span>
                        ) : (
                            <span className={backup.status === 'failed' ? 'text-danger' : 'text-fg-muted'}>
                                {statusLabel(backup.status)}
                            </span>
                        )}
                        <span className="ml-auto flex flex-wrap gap-2 text-xs">
                            {backup.copies.map((copy) => (
                                <span
                                    key={copy.destination}
                                    title={copy.detail ?? undefined}
                                    className={copy.status === 'failed' ? 'text-danger' : 'text-fg-muted'}
                                >
                                    {copy.destination}: {copy.status}
                                </span>
                            ))}
                        </span>
                    </summary>
                    {backup.copies
                        .filter((copy) => copy.status === 'failed' && copy.detail)
                        .map((copy) => (
                            <p key={copy.destination} className="mt-1 text-xs break-all text-danger">
                                {copy.destination}: {copy.detail}
                            </p>
                        ))}
                    <div className="mt-2 space-y-2">
                        <p className="font-mono text-xs text-fg-subtle">
                            {[...backup.volumes, ...backup.dumps.map((d) => `dump: ${d}`)].join(', ')}
                        </p>
                        {backup.status === 'succeeded' && (
                            <ConfirmForm
                                action={`/backups/${backup.uuid}/restores`}
                                method="post"
                                className="flex flex-wrap items-end gap-2"
                                options={{ preserveScroll: true }}
                                question={`Replace ${service.name}'s volumes with this backup? Its current data is overwritten.`}
                                confirmLabel="Restore"
                            >
                                {({ processing }) => (
                                    <>
                                        <select
                                            name="server"
                                            className="input w-auto"
                                            defaultValue={server?.uuid ?? 'local'}
                                        >
                                            <option value="local">This machine</option>
                                            {servers.map((s) => (
                                                <option key={s.uuid} value={s.uuid}>
                                                    {s.name}
                                                </option>
                                            ))}
                                        </select>
                                        <Button variant="ghost" disabled={processing} reason={busy}>
                                            Restore here
                                        </Button>
                                    </>
                                )}
                            </ConfirmForm>
                        )}
                        <pre className="max-h-64 overflow-auto rounded-lg border border-line bg-code p-3 font-mono text-xs whitespace-pre-wrap text-fg">
                            {backup.log ?? 'Waiting…'}
                        </pre>
                    </div>
                </details>
            ))}
            <Pagination state={page} label="Backups" />
        </section>
    );
}
