import { Form, Link, router, usePoll } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';

import BackupScheduleForm from '@/components/BackupScheduleForm';
import DumpBackupList from '@/components/DumpBackupList';
import StatusDot from '@/components/StatusDot';
import AppLayout from '@/layouts/AppLayout';
import type { Database, DumpBackup, Project, ProjectService, Server } from '@/types';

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
    const { start, stop } = usePoll(1500, { only: ['database', 'backups'] }, { autoStart: false });
    const wasBusy = useRef(active);
    const [reveal, setReveal] = useState(false);

    useEffect(() => {
        if (active) start();
        else stop();
        if (wasBusy.current && !active) router.reload();
        wasBusy.current = active;
    }, [active, start, stop]);

    const shown = (key: string, value: string) => (reveal || !/(PASSWORD|URL)$/.test(key) ? value : '••••••••');

    return (
        <AppLayout title={database.name}>
            <div className="flex flex-wrap items-center gap-3">
                <Link href={`/projects/${project.uuid}`} className="text-sm text-zinc-400 hover:text-white">
                    ← {project.name}
                </Link>
                <StatusDot status={database.status} />
                <h1 className="text-xl font-semibold">{database.name}</h1>
                <span className="text-sm text-zinc-500">
                    {engine.label} {database.version}
                </span>
                <span className="text-sm text-zinc-500">
                    {service ? `in ${service.name}` : `on ${server?.name ?? 'this machine'}`}
                </span>
                <div className="ml-auto flex gap-2">
                    {!service && (
                        <button
                            className="btn"
                            disabled={busy}
                            onClick={() =>
                                router.post(`/databases/${database.uuid}/deployments`, {}, { preserveScroll: true })
                            }
                        >
                            {database.status === 'new' ? 'Deploy' : 'Redeploy'}
                        </button>
                    )}
                    <a className="btn-ghost" href={`/databases/${database.uuid}/dump`}>
                        Download dump
                    </a>
                </div>
            </div>

            {service && (
                <section className="card text-sm text-zinc-400">
                    This database runs as <span className="font-mono">{database.container}</span> in the Compose file of{' '}
                    <Link href={`/services/${service.uuid}`} className="text-emerald-400 hover:underline">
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
                    <p className="text-xs text-zinc-500">
                        Services in {project.name} get these as <code>${'{VARIABLE}'}</code> in their Compose file, with
                        the right host for the machine they run on.
                    </p>
                    {connections.map((connection) => (
                        <div key={connection.label} className="space-y-1">
                            <h3 className="text-sm text-zinc-300">
                                {connection.label}:{' '}
                                <span className="font-mono">
                                    {connection.host}:{connection.port}
                                </span>
                            </h3>
                            <table className="w-full text-xs">
                                <tbody>
                                    {connection.variables.map((variable) => (
                                        <tr key={variable.key}>
                                            <td className="w-48 py-0.5 pr-3 font-mono text-zinc-400">{variable.key}</td>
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
                        <p className="text-xs text-amber-300">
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
                    <pre className="max-h-96 overflow-auto rounded-lg bg-black p-3 font-mono text-xs whitespace-pre-wrap text-zinc-300">
                        {database.log || 'Waiting…'}
                    </pre>
                </section>
            )}

            <section className="card space-y-3">
                <div className="flex flex-wrap items-center gap-2">
                    <h2 className="font-medium">Backups</h2>
                    {!service && (
                        <button
                            className="btn ml-auto"
                            disabled={busy || backingUp || destinations === 0 || database.status !== 'running'}
                            onClick={() =>
                                router.post(`/databases/${database.uuid}/backups`, {}, { preserveScroll: true })
                            }
                        >
                            Back up now
                        </button>
                    )}
                </div>
                <p className="text-sm text-zinc-400">
                    Backups take a dump with the engine&apos;s own tool ({dumpTool[engine.key] ?? 'mariadb-dump'}),
                    which is consistent while the database runs, so nothing stops.
                </p>
                {service ? (
                    <p className="text-sm text-zinc-400">
                        This one is dumped with every backup of{' '}
                        <Link href={`/services/${service.uuid}`} className="text-emerald-400 hover:underline">
                            {service.name}
                        </Link>
                        , next to its volume, and restored with that service.
                    </p>
                ) : (
                    <>
                        {destinations === 0 && (
                            <p className="text-sm text-amber-300">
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
                        <p className="text-xs text-zinc-500">
                            Data volume: <span className="font-mono">{database.container}-data</span>. Restoring empties
                            it, lets the engine set it up again with the same credentials, then loads the dump.
                        </p>
                        <DumpBackupList
                            backups={backups}
                            action={(backup) => (
                                <button
                                    className="btn-danger"
                                    disabled={busy || backingUp}
                                    onClick={() => {
                                        if (
                                            window.confirm(
                                                `Replace everything in ${database.name} with the backup from ${backup.created_at}? Changes since then are lost.`,
                                            )
                                        )
                                            router.post(
                                                `/database-backups/${backup.uuid}/restores`,
                                                {},
                                                { preserveScroll: true },
                                            );
                                    }}
                                >
                                    Restore this backup
                                </button>
                            )}
                        />
                    </>
                )}
            </section>

            <Form
                action={`/databases/${database.uuid}`}
                method="delete"
                className="card space-y-3 border-red-900/60"
                onBefore={() => window.confirm(`Remove ${database.name}?`)}
            >
                {({ processing }) => (
                    <>
                        <h2 className="font-medium">Remove</h2>
                        {service ? (
                            <p className="text-sm text-zinc-400">
                                Stops managing it. The container and the Compose file stay as they are.
                            </p>
                        ) : (
                            <>
                                <p className="text-sm text-zinc-400">
                                    Removes the container. The data volume stays unless you tick the box below.
                                </p>
                                <label className="flex items-center gap-2 text-sm">
                                    <input type="checkbox" name="volume" value="1" /> Also delete its data volume
                                </label>
                                <label className="flex items-center gap-2 text-sm">
                                    <input type="checkbox" name="forget" value="1" /> Only remove it from the hub, touch
                                    nothing on the machine
                                </label>
                            </>
                        )}
                        <button className="btn-danger" disabled={processing || busy}>
                            {service ? 'Stop managing' : 'Remove database'}
                        </button>
                    </>
                )}
            </Form>
        </AppLayout>
    );
}
