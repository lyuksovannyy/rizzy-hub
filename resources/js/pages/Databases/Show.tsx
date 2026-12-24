import { Link, router, usePoll } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';

import BackupScheduleForm from '@/components/BackupScheduleForm';
import DumpBackupList from '@/components/DumpBackupList';
import StatusDot, { statusLabel } from '@/components/StatusDot';
import Button from '@/components/ui/Button';
import PageHeader from '@/components/ui/PageHeader';
import Reason from '@/components/ui/Reason';
import AppLayout from '@/layouts/AppLayout';
import type { Database, DumpBackup, Project, ProjectService, Server } from '@/types';
import { confirm } from '@/lib/confirm';
import ConfirmForm from '@/components/ConfirmForm';
import { Checkbox } from '@/components/ui/base/checkbox';
import { formatTime } from '@/lib/time';
import { reloadUnattended } from '@/lib/unlock';

const dumpTool: Record<string, string> = {
    postgres: 'pg_dumpall',
    mongodb: 'mongodump',
    mysql: 'mysqldump',
};

interface Connection {
    label: string;
    host: string;
    port: number;
    variables: { key: string; value: string }[];
}

export default function DatabaseShow({
    database,
    project,
    server,
    service,
    engine,
    connections,
    backups,
    destinations,
    timezone,
}: {
    database: Database;
    project: Project;
    server: Server | null;
    service: ProjectService | null;
    engine: { key: string; label: string; image: string };
    connections: Connection[];
    backups: DumpBackup[];
    destinations: number;
    timezone: string;
}) {
    const busy = ['deploying', 'removing', 'restoring'].includes(database.status);
    const backingUp = backups.some((b) => b.status === 'queued' || b.status === 'running');
    const active = busy || backingUp;
    const busyReason = busy
        ? `${statusLabel(database.status)}: the other actions return when it finishes.`
        : backingUp
          ? 'A backup is running: the other actions return when it finishes.'
          : null;
    const backupBlocked =
        busyReason ??
        (destinations === 0
            ? 'Add an S3 destination first.'
            : database.status !== 'running'
              ? 'Backups need the database running. Deploy it first.'
              : null);
    const { start, stop } = usePoll(1500, { only: ['database', 'backups'] }, { autoStart: false });
    const wasBusy = useRef(active);
    const [reveal, setReveal] = useState(false);

    useEffect(() => {
        if (active) start();
        else stop();
        if (wasBusy.current && !active) reloadUnattended();
        wasBusy.current = active;
    }, [active, start, stop]);

    const shown = (key: string, value: string) => (reveal || !/(PASSWORD|URL)$/.test(key) ? value : '••••••••');

    return (
        <AppLayout
            title={database.name}
            crumbs={[
                { label: project.name, href: `/projects/${project.uuid}` },
                ...(service ? [{ label: service.name, href: `/services/${service.uuid}` }] : []),
                { label: database.name },
            ]}
        >
            <PageHeader
                status={<StatusDot status={database.status} />}
                title={database.name}
                description={
                    <>
                        {engine.label} {database.version} ·{' '}
                        {service ? `in ${service.name}` : `on ${server?.name ?? 'this machine'}`}
                    </>
                }
                actions={
                    <>
                        {!service && (
                            <Button
                                reason={busyReason}
                                onClick={() =>
                                    router.post(`/databases/${database.uuid}/deployments`, {}, { preserveScroll: true })
                                }
                            >
                                {database.status === 'new' ? 'Deploy' : 'Redeploy'}
                            </Button>
                        )}
                        <a className="btn-ghost" href={`/databases/${database.uuid}/dump`}>
                            Download dump
                        </a>
                    </>
                }
            />
            <Reason>{busyReason}</Reason>

            {service && (
                <section className="card text-sm text-fg-muted">
                    This database runs as <span className="font-mono">{database.container}</span> in the Compose file of{' '}
                    <Link href={`/services/${service.uuid}`} className="text-accent-ink hover:underline">
                        {service.name}
                    </Link>
                    . The hub only dumps it, using the credentials from that container&apos;s environment; deploying and
                    connecting stay with the service.
                </section>
            )}

            {connections.length > 0 && (
                <section className="card space-y-4">
                    <div className="flex items-center">
                        <h2 className="font-medium">Connecting</h2>
                        <button className="btn-ghost ml-auto text-xs" onClick={() => setReveal(!reveal)}>
                            {reveal ? 'Hide secrets' : 'Show secrets'}
                        </button>
                    </div>
                    <p className="text-xs text-fg-subtle">
                        Services in {project.name} get these as <code>${'{VARIABLE}'}</code> in their Compose file, with
                        the right host for the machine they run on.
                    </p>
                    {connections.map((connection) => (
                        <div key={connection.label} className="space-y-1">
                            <h3 className="text-sm text-fg">
                                {connection.label}:{' '}
                                <span className="font-mono">
                                    {connection.host}:{connection.port}
                                </span>
                            </h3>
                            <table className="w-full text-xs">
                                <tbody>
                                    {connection.variables.map((variable) => (
                                        <tr key={variable.key}>
                                            <td className="w-48 py-0.5 pr-3 font-mono text-fg-muted">{variable.key}</td>
                                            <td className="font-mono break-all">
                                                {shown(variable.key, variable.value)}
                                            </td>
                                        </tr>
                                    ))}
                                </tbody>
                            </table>
                        </div>
                    ))}
                    {connections.length < 2 && (
                        <p className="text-xs text-warning">
                            Only services on the same machine can reach this database. To reach it from other servers,
                            connect its machine to WireGuard (for the hub&apos;s own machine: Add this machine on the
                            Servers page), then deploy the database again.
                        </p>
                    )}
                </section>
            )}

            {database.log !== null && !service && (
                <section className="card space-y-2">
                    <h2 className="font-medium">Last operation</h2>
                    <pre className="max-h-96 overflow-auto rounded-lg border border-line bg-code p-3 font-mono text-xs whitespace-pre-wrap text-fg">
                        {database.log || 'Waiting…'}
                    </pre>
                </section>
            )}

            <section className="card space-y-3">
                <div className="flex flex-wrap items-center gap-2">
                    <h2 className="font-medium">Backups</h2>
                    {!service && (
                        <Button
                            className="ml-auto"
                            reason={backupBlocked}
                            onClick={() =>
                                router.post(`/databases/${database.uuid}/backups`, {}, { preserveScroll: true })
                            }
                        >
                            Back up now
                        </Button>
                    )}
                </div>
                {!service && destinations > 0 && !busyReason && <Reason>{backupBlocked}</Reason>}
                <p className="text-sm text-fg-muted">
                    Backups take a dump with the engine&apos;s own tool ({dumpTool[engine.key] ?? 'mariadb-dump'}),
                    which is consistent while the database runs, so nothing stops.
                </p>
                {service ? (
                    <p className="text-sm text-fg-muted">
                        This one is dumped with every backup of{' '}
                        <Link href={`/services/${service.uuid}`} className="text-accent-ink hover:underline">
                            {service.name}
                        </Link>
                        , next to its volume, and restored with that service.
                    </p>
                ) : (
                    <>
                        {destinations === 0 && (
                            <p className="text-sm text-warning">
                                Backups need an S3 destination.{' '}
                                <Link href="/s3" className="underline">
                                    Configure one
                                </Link>{' '}
                                to turn them on.
                            </p>
                        )}
                        <BackupScheduleForm
                            action={`/databases/${database.uuid}/backup-schedule`}
                            schedule={database.backup_schedule}
                            keep={database.backup_keep}
                            hour={database.backup_hour}
                            timezone={timezone}
                        />
                        <p className="text-xs text-fg-subtle">
                            Data volume: <span className="font-mono">{database.container}-data</span>. Restoring empties
                            it, lets the engine set it up again with the same credentials, then loads the dump.
                        </p>
                        <DumpBackupList
                            backups={backups}
                            action={(backup) => (
                                <Button
                                    variant="danger"
                                    reason={busyReason}
                                    onClick={() =>
                                        void confirm(
                                            `Replace everything in ${database.name} with the backup from ${formatTime(backup.created_at)}? Changes since then are lost.`,
                                            { action: 'Restore' },
                                        ).then(
                                            (yes) =>
                                                yes &&
                                                router.post(
                                                    `/database-backups/${backup.uuid}/restores`,
                                                    {},
                                                    { preserveScroll: true },
                                                ),
                                        )
                                    }
                                >
                                    Restore this backup
                                </Button>
                            )}
                        />
                    </>
                )}
            </section>

            <ConfirmForm
                action={`/databases/${database.uuid}`}
                method="delete"
                className="card space-y-3 border-danger/40"
                question={`Remove ${database.name}?`}
                confirmLabel="Remove"
            >
                {({ processing }) => (
                    <>
                        <h2 className="font-medium">Remove</h2>
                        {service ? (
                            <p className="text-sm text-fg-muted">
                                Stops managing it. The container and the Compose file stay as they are.
                            </p>
                        ) : (
                            <>
                                <p className="text-sm text-fg-muted">
                                    Removes the container. The data volume stays unless you tick the box below.
                                </p>
                                <label className="flex items-center gap-2 text-sm">
                                    <Checkbox name="volume" value="1" /> Also delete its data volume
                                </label>
                                <label className="flex items-center gap-2 text-sm">
                                    <Checkbox name="forget" value="1" /> Only remove it from the hub, touch nothing on
                                    the machine
                                </label>
                            </>
                        )}
                        <Reason>{busyReason}</Reason>
                        <Button variant="danger" disabled={processing} reason={busyReason}>
                            {service ? 'Stop managing' : 'Remove database'}
                        </Button>
                    </>
                )}
            </ConfirmForm>
        </AppLayout>
    );
}
