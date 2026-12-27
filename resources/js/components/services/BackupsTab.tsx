import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import BackupScheduleForm from '@/components/BackupScheduleForm';
import { backupColumns, byDay, isRestorable } from '@/components/history/cells';
import OperationLog from '@/components/history/OperationLog';
import { notReady } from '@/components/servers/readiness';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import Reason from '@/components/ui/Reason';
import SelectField from '@/components/ui/SelectField';
import Status from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import SectionHeader from '@/components/ui/SectionHeader';
import { useLast } from '@/lib/last';
import { formatTime } from '@/lib/time';
import type { ProjectService, Server } from '@/types';
import type { BackupRow, Paged } from '@/types/history';

const groupings = [byDay<BackupRow>()];
const copies = (backup: BackupRow) => ({
    held: backup.copies.filter((copy) => copy.status === 'succeeded').map((copy) => copy.destination),
    of: backup.copies.length,
});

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
    backups: Paged<BackupRow>;
    /** The names of the S3 destinations. */
    destinations: string[];
    timezone: string;
    server: Server | null;
    servers: Server[];
    hasVolumes: boolean;
    busy: string | null;
}) {
    const [restoring, setRestoring] = useState<BackupRow | null>(null);
    const chosen = useLast(restoring);
    const none = destinations.length === 0;
    const blocked = none ? 'Add an S3 destination first.' : !hasVolumes ? 'No named volumes to back up.' : null;

    return (
        <>
            <section className="card space-y-3">
                <h2 className="text-base font-medium">Backup schedule</h2>
                {none && (
                    <p className="text-sm text-warning">
                        Backups need an S3 destination.{' '}
                        <Link href="/s3" className="underline">
                            Configure one
                        </Link>{' '}
                        to turn them on.
                    </p>
                )}
                {destinations.length === 1 && (
                    <p className="text-xs text-fg-muted">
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
            </section>

            <section className="space-y-3">
                <SectionHeader
                    title="Backups"
                    actions={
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
                    }
                />
                {/* Having no destination has its own warning above. */}
                {!none && <Reason>{blocked}</Reason>}
                <DataList
                    id="service-backups"
                    label="Backups"
                    noun={['backup', 'backups']}
                    rowId={(backup) => backup.uuid}
                    columns={backupColumns(destinations, copies)}
                    groupings={groupings}
                    initial={{ sort: [{ id: 'created', desc: true }] }}
                    source={{ kind: 'server', only: ['backups'], ...backups }}
                    actions={(backup) => ({
                        primary: isRestorable(backup.status)
                            ? { label: 'Restore', reason: busy, onSelect: () => setRestoring(backup) }
                            : null,
                    })}
                    expand={(backup) => <BackupDetails backup={backup} />}
                    empty={
                        <EmptyState icon="backups" title="No backups yet">
                            The first one is made on the schedule above, or now.
                        </EmptyState>
                    }
                />
            </section>

            <Dialog
                open={restoring !== null}
                onClose={() => setRestoring(null)}
                title="Restore a backup"
                description={
                    chosen && (
                        <>
                            {service.name}, made <Time value={chosen.created_at} form="full" />
                        </>
                    )
                }
            >
                {chosen && (
                    <Form
                        action={`/backups/${chosen.uuid}/restores`}
                        method="post"
                        className="space-y-4"
                        options={{ preserveScroll: true }}
                        onSuccess={() => setRestoring(null)}
                    >
                        {({ errors, processing }) => (
                            <>
                                <p className="text-sm text-fg-muted">
                                    Replaces the data in {service.name}&apos;s volumes with this backup&apos;s, then
                                    deploys the service. Changes since then are lost.
                                </p>
                                <SelectField
                                    name="server"
                                    label="Restore on"
                                    defaultValue={server?.uuid ?? 'local'}
                                    options={[
                                        { value: 'local', label: 'This machine' },
                                        ...servers.map(({ uuid, name, status }) => {
                                            const problem = notReady(status);
                                            return {
                                                value: uuid,
                                                label: problem ? `${name}, ${problem}` : name,
                                                // The service's own server stays open whatever its last check
                                                // said, or the dialog would start on a choice nobody can send.
                                                disabled: problem !== null && uuid !== server?.uuid,
                                            };
                                        }),
                                    ]}
                                    hint="On another machine, the service moves there. What runs on the old one stays until you remove it."
                                    error={errors.server}
                                />
                                <Reason>{busy}</Reason>
                                <div className="flex justify-end gap-2">
                                    <Button type="button" variant="ghost" onClick={() => setRestoring(null)}>
                                        Cancel
                                    </Button>
                                    <Button variant="danger" disabled={processing} reason={busy}>
                                        {processing ? 'Restoring…' : 'Restore'}
                                    </Button>
                                </div>
                            </>
                        )}
                    </Form>
                )}
            </Dialog>
        </>
    );
}

function BackupDetails({ backup }: { backup: BackupRow }) {
    const contents = [...backup.volumes, ...backup.dumps.map((file) => `dump: ${file}`)];

    return (
        <div className="space-y-3 py-1 text-sm">
            {backup.reason && <p className="wrap-anywhere text-danger">{backup.reason}</p>}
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
            {contents.length > 0 && (
                <p className="font-mono text-xs text-fg-muted">
                    <Breakable>{contents.join(', ')}</Breakable>
                </p>
            )}
            <OperationLog
                url={`/backups/${backup.uuid}/log`}
                label={`Backup, ${formatTime(backup.created_at)}`}
                status={backup.status}
            />
        </div>
    );
}
