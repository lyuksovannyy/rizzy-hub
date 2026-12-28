import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import BackupScheduleForm from '@/components/BackupScheduleForm';
import DumpBackupList from '@/components/DumpBackupList';
import BackupStanding from '@/components/services/BackupStanding';
import LiveStatus from '@/components/services/LiveStatus';
import { Checkbox } from '@/components/ui/base/checkbox';
import MachineName from '@/components/servers/MachineName';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import EntityName from '@/components/ui/EntityName';
import LogView from '@/components/ui/LogView';
import Menu, { MenuItem } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import Reason from '@/components/ui/Reason';
import Segmented from '@/components/ui/Segmented';
import Status, { statusLabel } from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import SectionHeader from '@/components/ui/SectionHeader';
import AppLayout from '@/layouts/AppLayout';
import type { Database, Project, ProjectService, Server } from '@/types';
import { confirm } from '@/lib/confirm';
import { engineLabel } from '@/lib/engines';
import type { EngineChoice } from '@/lib/engines';
import { formatTime } from '@/lib/time';
import { download } from '@/lib/unsavedText';
import { isWorking } from '@/lib/workload';
import { useFollow } from '@/lib/useFollow';
import type { BackupReport } from '@/types/backups';
import type { Seen } from '@/types/health';
import type { Display } from '@/types/look';
import type { DumpBackupRow, Paged } from '@/types/history';

interface Connection {
    label: string;
    host: string;
    port: number;
    variables: { key: string; value: string }[];
}

export default function DatabaseShow({
    database,
    display,
    project,
    server,
    service,
    app_icon,
    engines,
    dump_tool,
    connections,
    backups,
    backing_up,
    last_operation,
    destinations,
    timezone,
    service_backs_up,
    report,
}: {
    database: Database & { seen?: Seen | null };
    /** The name and icon its Compose file gives it. Null for one the hub runs on its own. */
    display: Display | null;
    project: Project;
    server: Server | null;
    service: ProjectService | null;
    /** The logo of the catalog app its service is, drawn while nobody chose an icon. */
    app_icon: `brand:${string}` | null;
    engines: EngineChoice[];
    /** The program that writes its dump. Null for an engine without one, which is copied with its volume. */
    dump_tool: string | null;
    connections: Connection[];
    backups: Paged<DumpBackupRow>;
    backing_up: boolean;
    /** The last deploy, restore or removal; its log is the database's. Null before the first. */
    last_operation: { status: 'running' | 'succeeded' | 'failed'; at: string | null } | null;
    /** The names of the S3 destinations. */
    destinations: string[];
    timezone: string;
    /** Whether its service is backed up by itself. */
    service_backs_up: boolean;
    /** How well it is backed up. Null for one that is backed up with its service. */
    report: BackupReport | null;
}) {
    const title = display?.name || database.name;
    const brand = engines.find(({ key }) => key === database.engine)?.brand;
    const busy = isWorking(database.status);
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
    const [removing, setRemoving] = useState(false);
    // Folded while all is well. What the reader does with it wins.
    const [logOpen, setLogOpen] = useState<boolean | null>(null);
    const openLog = logOpen ?? last_operation?.status !== 'succeeded';

    useFollow(busyReason !== null, ['database', 'backups', 'backing_up', 'last_operation', 'report']);

    const restore = async (backup: DumpBackupRow) => {
        const question = `Replace everything in ${database.name} with the backup from ${formatTime(backup.created_at)}? Changes since then are lost.`;
        if (await confirm(question, { action: 'Restore' })) {
            router.post(`/database-backups/${backup.uuid}/restores`, {}, { preserveScroll: true });
        }
    };

    return (
        <AppLayout
            title={title}
            crumbs={[
                { label: project.name, href: `/projects/${project.uuid}` },
                ...(service ? [{ label: service.name, href: `/services/${service.uuid}` }] : []),
                { label: title },
            ]}
        >
            <PageHeader
                icon={brand ? `brand:${brand}` : 'databases'}
                look={{ icon: display?.icon ?? null, color: null }}
                title={title}
                description={
                    <span className="tap-links">
                        <LiveStatus status={database.status} seen={database.seen} /> ·{' '}
                        {engineLabel(engines, database.engine)} {database.version} ·{' '}
                        {service ? (
                            <>
                                in{' '}
                                <EntityName
                                    name={service.name}
                                    look={service}
                                    fallback={app_icon ?? 'services'}
                                    href={`/services/${service.uuid}`}
                                />
                            </>
                        ) : (
                            <>
                                on <MachineName server={server} />
                            </>
                        )}
                    </span>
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
                        {dump_tool && (
                            <Button
                                type="button"
                                variant="ghost"
                                onClick={() => download(`/databases/${database.uuid}/dump`)}
                            >
                                Download dump
                            </Button>
                        )}
                        <Menu label={`Actions for ${title}`}>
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
                    . {dump_tool && "The hub only dumps it, using the credentials from that container's environment. "}
                    Deploying and connecting stay with the service.
                </section>
            )}

            {connections.length > 0 && <Connecting connections={connections} project={project.name} />}

            {last_operation && !service && (
                <details className="card" open={openLog} onToggle={(event) => setLogOpen(event.currentTarget.open)}>
                    <summary className="flex cursor-pointer flex-wrap items-center gap-x-3 gap-y-1 text-sm">
                        <h2 className="text-base font-medium">Last operation</h2>
                        <Status value={last_operation.status} kind="job" />
                        {last_operation.at && <Time value={last_operation.at} className="text-fg-muted" />}
                    </summary>
                    <div className="pt-3">
                        <LogView
                            label="Its log"
                            text={database.log ?? ''}
                            follow
                            empty={busy ? 'Waiting for the first line' : 'It left no log'}
                            className="max-h-96"
                        />
                    </div>
                </details>
            )}

            {!service && report && <BackupStanding report={report} />}

            <section className="card space-y-3">
                <h2 className="text-base font-medium">{service ? 'Backups' : 'Backup schedule'}</h2>
                {dump_tool && (
                    <p className="text-sm text-fg-muted">
                        Backups take a dump with the engine&apos;s own tool ({dump_tool}), which is consistent while the
                        database runs, so nothing stops.
                    </p>
                )}
                {service ? (
                    <p className="text-sm text-fg-muted">
                        {dump_tool
                            ? 'This one is dumped with every backup of'
                            : `${engineLabel(engines, database.engine)} has no dump. Its volume is copied with every backup of`}{' '}
                        <Link
                            href={`/services/${service.uuid}?tab=backups`}
                            className="text-accent-ink hover:underline"
                        >
                            {service.name}
                        </Link>
                        {dump_tool ? ', next to its volume,' : ''} and restored with that service.{' '}
                        {!service_backs_up && 'That service has its backups off, so only the ones you make cover it.'}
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
                    <SectionHeader
                        title="Backups"
                        actions={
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
                    />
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
                title={service ? `Stop managing ${title}?` : `Remove ${title}?`}
            >
                <Form action={`/databases/${database.uuid}`} method="delete" className="space-y-3">
                    {({ processing }) => (
                        <>
                            {service ? (
                                <p className="text-sm text-fg-muted">
                                    {dump_tool
                                        ? 'The hub stops dumping it.'
                                        : 'The hub no longer lists it. Its volume is still copied with the service.'}{' '}
                                    The container and the Compose file stay as they are.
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

/** Where services find the database. The variables have the same names everywhere, so one address shows at a time. */
function Connecting({ connections, project }: { connections: Connection[]; project: string }) {
    const [from, setFrom] = useState(connections[0].label);
    const [reveal, setReveal] = useState(false);
    const connection = connections.find(({ label }) => label === from) ?? connections[0];
    const shown = (key: string, value: string) => (reveal || !/(PASSWORD|URL)$/.test(key) ? value : '••••••••');

    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                <h2 className="mr-auto text-base font-medium">Connecting</h2>
                {connections.length > 1 && (
                    <Segmented
                        label="Connecting from"
                        value={connection.label}
                        options={connections.map(({ label }) => ({ value: label, label }))}
                        onChange={setFrom}
                    />
                )}
                <Button type="button" variant="ghost" onClick={() => setReveal(!reveal)}>
                    {reveal ? 'Hide secrets' : 'Show secrets'}
                </Button>
            </div>
            <p className="max-w-prose text-sm text-fg-muted">
                Services in {project} get these as <code>${'{VARIABLE}'}</code> in their Compose file, with the right
                host for the machine they run on.
            </p>
            <dl className="grid gap-x-6 gap-y-1.5 text-sm sm:grid-cols-[auto_minmax(0,1fr)]">
                {connection.variables.map((variable) => (
                    <div key={variable.key} className="contents">
                        <dt className="font-mono text-fg-muted max-sm:mt-1">{variable.key}</dt>
                        <dd className="min-w-0 font-mono">
                            <Breakable>{shown(variable.key, variable.value)}</Breakable>
                        </dd>
                    </div>
                ))}
            </dl>
            {connections.length < 2 && (
                <p className="text-xs text-warning">
                    Only services on the same machine can reach this database. To reach it from other servers, connect
                    its machine to WireGuard (for the hub&apos;s own machine: Add this machine on the Servers page),
                    then deploy the database again.
                </p>
            )}
        </section>
    );
}
