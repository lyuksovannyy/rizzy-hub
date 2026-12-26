import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import BackupScheduleForm from '@/components/BackupScheduleForm';
import DumpBackupList from '@/components/DumpBackupList';
import LiveStatus from '@/components/services/LiveStatus';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import LogView from '@/components/ui/LogView';
import Menu, { MenuItem } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import Reason from '@/components/ui/Reason';
import { statusLabel } from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import type { Database, Project, ProjectService, Server } from '@/types';
import { confirm } from '@/lib/confirm';
import { formatTime } from '@/lib/time';
import { useFollow } from '@/lib/useFollow';
import type { Seen } from '@/types/health';
import type { DumpBackupRow, Paged } from '@/types/history';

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
    backing_up,
    destinations,
    timezone,
}: {
    database: Database & { seen?: Seen | null };
    project: Project;
    server: Server | null;
    service: ProjectService | null;
    engine: { key: string; label: string; image: string };
    connections: Connection[];
    backups: Paged<DumpBackupRow>;
    backing_up: boolean;
    /** The names of the S3 destinations. */
    destinations: string[];
    timezone: string;
}) {
    const busy = ['deploying', 'removing', 'restoring'].includes(database.status);
    const busyReason = busy
        ? `${statusLabel(database.status)}: the other actions return when it finishes.`
        : backing_up
          ? 'A backup is running: the other actions return when it finishes.'
          : null;
    const backupBlocked =
        busyReason ??
        (destinations.length === 0
            ? 'Add an S3 destination first.'
            : database.status !== 'running'
              ? 'Backups need the database running. Deploy it first.'
              : null);
    const [reveal, setReveal] = useState(false);
    const [removing, setRemoving] = useState(false);

    useFollow(busyReason !== null, ['database', 'backups', 'backing_up']);

    const restore = async (backup: DumpBackupRow) => {
        const question = `Replace everything in ${database.name} with the backup from ${formatTime(backup.created_at)}? Changes since then are lost.`;
        if (await confirm(question, { action: 'Restore' })) {
            router.post(`/database-backups/${backup.uuid}/restores`, {}, { preserveScroll: true });
        }
    };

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
                icon="databases"
                title={database.name}
                description={
                    <>
                        <LiveStatus status={database.status} seen={database.seen} /> · {engine.label} {database.version}{' '}
                        · {service ? `in ${service.name}` : `on ${server?.name ?? 'this machine'}`}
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
                        <Menu label={`Actions for ${database.name}`}>
                            {(close) => (
                                <MenuItem
                                    icon="delete"
                                    danger
                                    onSelect={() => {
                                        close();
                                        setRemoving(true);
                                    }}
                                >
                                    {service ? 'Stop managing…' : 'Remove database…'}
                                </MenuItem>
                            )}
                        </Menu>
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
                        <h2 className="text-base font-medium">Connecting</h2>
                        <button className="btn-ghost ml-auto text-xs" onClick={() => setReveal(!reveal)}>
                            {reveal ? 'Hide secrets' : 'Show secrets'}
                        </button>
                    </div>
                    <p className="text-xs text-fg-muted">
                        Services in {project.name} get these as <code>${'{VARIABLE}'}</code> in their Compose file, with
                        the right host for the machine they run on.
                    </p>
                    {connections.map((connection) => (
                        <div key={connection.label} className="space-y-1">
                            <h3 id={`variables-${connection.label}`} className="text-sm text-fg">
                                {connection.label}:{' '}
                                <span className="font-mono">
                                    {connection.host}:{connection.port}
                                </span>
                            </h3>
                            <table className="w-full text-xs" aria-labelledby={`variables-${connection.label}`}>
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
                <section>
                    <LogView
                        label="Last operation"
                        text={database.log}
                        follow
                        empty={busy ? 'Waiting for the first line' : 'It left no log'}
                        className="max-h-96"
                    />
                </section>
            )}

            <section className="card space-y-3">
                <h2 className="text-base font-medium">{service ? 'Backups' : 'Backup schedule'}</h2>
                <p className="text-sm text-fg-muted">
                    Backups take a dump with the engine&apos;s own tool ({dumpTool[engine.key] ?? 'mariadb-dump'}),
                    which is consistent while the database runs, so nothing stops.
                </p>
                {service ? (
                    <p className="text-sm text-fg-muted">
                        This one is dumped with every backup of{' '}
                        <Link
                            href={`/services/${service.uuid}?tab=backups`}
                            className="text-accent-ink hover:underline"
                        >
                            {service.name}
                        </Link>
                        , next to its volume, and restored with that service.
                    </p>
                ) : (
                    <>
                        {destinations.length === 0 && (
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
                        <p className="text-xs text-fg-muted">
                            Data volume: <span className="font-mono">{database.container}-data</span>. Restoring empties
                            it, lets the engine set it up again with the same credentials, then loads the dump.
                        </p>
                    </>
                )}
            </section>

            {!service && (
                <section className="space-y-3">
                    <h2 className="text-base font-medium">Backups</h2>
                    {destinations.length > 0 && !busyReason && <Reason>{backupBlocked}</Reason>}
                    <DumpBackupList
                        id="database-backups"
                        logs="/database-backups"
                        backups={backups}
                        destinations={destinations}
                        restore={(backup) => ({
                            label: 'Restore',
                            reason: busyReason,
                            onSelect: () => restore(backup),
                        })}
                        toolbar={
                            <Button
                                variant="ghost"
                                icon="backups"
                                reason={backupBlocked}
                                onClick={() =>
                                    router.post(`/databases/${database.uuid}/backups`, {}, { preserveScroll: true })
                                }
                            >
                                Back up now
                            </Button>
                        }
                        empty={
                            <EmptyState icon="backups" title="No backups yet">
                                The first one is made on the schedule above, or now.
                            </EmptyState>
                        }
                    />
                </section>
            )}

            <Dialog
                open={removing}
                onClose={() => setRemoving(false)}
                title={service ? `Stop managing ${database.name}?` : `Remove ${database.name}?`}
            >
                <Form action={`/databases/${database.uuid}`} method="delete" className="space-y-3">
                    {({ processing }) => (
                        <>
                            {service ? (
                                <p className="text-sm text-fg-muted">
                                    The hub stops dumping it. The container and the Compose file stay as they are.
                                </p>
                            ) : (
                                <>
                                    <p className="text-sm text-fg-muted">
                                        Removes the container. The data volume stays unless you tick the box.
                                    </p>
                                    <label className="flex items-center gap-2 text-sm">
                                        <Checkbox name="volume" value="1" /> Also delete its data volume (its data)
                                    </label>
                                    <label className="flex items-center gap-2 text-sm">
                                        <Checkbox name="forget" value="1" /> Only remove it from the hub, touch nothing
                                        on the machine
                                    </label>
                                </>
                            )}
                            <Reason>{busyReason}</Reason>
                            <div className="flex justify-end gap-2 pt-1">
                                <Button type="button" variant="ghost" onClick={() => setRemoving(false)}>
                                    Cancel
                                </Button>
                                <Button variant="danger" disabled={processing} reason={busyReason}>
                                    {service ? 'Stop managing' : 'Remove database'}
                                </Button>
                            </div>
                        </>
                    )}
                </Form>
            </Dialog>
        </AppLayout>
    );
}
