import { Form, Link, router, usePoll } from '@inertiajs/react';
import { useEffect, useRef } from 'react';

import StatusDot from '@/components/StatusDot';
import AppLayout from '@/layouts/AppLayout';
import type { Backup, Container, Deployment, Project, ProjectService, Server, Volume, VolumeKind } from '@/types';

interface StackInfo {
    volumes: Volume[];
    warnings: string[];
    error: string | null;
}

const volumeNote: Record<VolumeKind, string> = {
    named: 'backed up',
    external: 'shared with other services, not backed up',
    bind: 'host path, not backed up',
};

export default function ServiceShow({
    service,
    project,
    server,
    target,
    env,
    stack,
    deployments,
    backups,
    destinations,
    servers,
    containers,
}: {
    service: ProjectService;
    project: Project;
    server: Server | null;
    target: string;
    env: string;
    stack: StackInfo;
    deployments: Deployment[];
    backups: Backup[];
    destinations: number;
    servers: Server[];
    containers: { list: Container[]; error: string | null };
}) {
    const isActive = (status: string) => status === 'queued' || status === 'running';
    const active = deployments.some((d) => isActive(d.status)) || backups.some((b) => isActive(b.status));
    const { start, stop } = usePoll(1500, { only: ['service', 'deployments', 'backups'] }, { autoStart: false });
    const wasActive = useRef(active);

    useEffect(() => {
        if (active) start();
        else stop();
        if (wasActive.current && !active) router.reload();
        wasActive.current = active;
    }, [active, start, stop]);

    const post = (path: string) => router.post(path, {}, { preserveScroll: true });

    return (
        <AppLayout title={service.name}>
            <div className="flex flex-wrap items-center gap-3">
                <Link href={`/projects/${project.id}`} className="text-sm text-zinc-400 hover:text-white">
                    ← {project.name}
                </Link>
                <StatusDot status={service.status} />
                <h1 className="text-xl font-semibold">{service.name}</h1>
                <span className="font-mono text-xs text-zinc-500">{service.app_name}</span>
                <span className="text-sm text-zinc-500">on {server?.name ?? 'this machine'}</span>
                <div className="ml-auto flex gap-2">
                    <button
                        className="btn"
                        disabled={active}
                        onClick={() => post(`/services/${service.id}/deployments`)}
                    >
                        {service.status === 'new' ? 'Deploy' : 'Redeploy'}
                    </button>
                    <button
                        className="btn-ghost"
                        disabled={active}
                        onClick={() => post(`/services/${service.id}/stops`)}
                    >
                        Stop
                    </button>
                </div>
            </div>

            <section className="card space-y-2">
                <h2 className="font-medium">Containers</h2>
                {containers.error && <p className="text-sm text-red-300">{containers.error}</p>}
                {!containers.error && containers.list.length === 0 && (
                    <p className="text-sm text-zinc-500">Nothing running yet. Deploy to start it.</p>
                )}
                {containers.list.map((container) => (
                    <div key={container.id} className="flex flex-wrap items-center gap-3 text-sm">
                        <StatusDot status={container.state === 'running' ? 'running' : 'stopped'} />
                        <span className="font-mono">{container.name}</span>
                        <span className="text-zinc-500">{container.image}</span>
                        <span className="text-zinc-500">{container.ports.join(', ')}</span>
                        <span className="text-xs text-zinc-500">{container.status}</span>
                        <Link
                            href={`/containers/${target}/${container.name}/logs`}
                            className="ml-auto text-xs text-emerald-400 hover:underline"
                        >
                            Logs
                        </Link>
                    </div>
                ))}
            </section>

            <section className="card space-y-2">
                <h2 className="font-medium">Deployments</h2>
                {deployments.length === 0 && <p className="text-sm text-zinc-500">None yet.</p>}
                {deployments.map((deployment, index) => (
                    <details key={deployment.id} open={index === 0} className="text-sm">
                        <summary className="flex cursor-pointer items-center gap-3">
                            <StatusDot status={deployment.status === 'running' ? 'deploying' : deployment.status} />
                            <span className="font-medium">{deployment.action}</span>
                            <span className="text-zinc-400">{deployment.status}</span>
                            <span className="ml-auto text-xs text-zinc-500">{deployment.created_at}</span>
                        </summary>
                        <pre className="mt-2 max-h-96 overflow-auto rounded-lg bg-black p-3 font-mono text-xs whitespace-pre-wrap text-zinc-300">
                            {deployment.log ?? 'Waiting…'}
                        </pre>
                    </details>
                ))}
            </section>

            <Backups
                service={service}
                backups={backups}
                destinations={destinations}
                servers={servers}
                hasVolumes={stack.volumes.some((v) => v.kind === 'named')}
                active={active}
            />

            <section className="card space-y-2">
                <h2 className="font-medium">Volumes</h2>
                {stack.volumes.length === 0 && <p className="text-sm text-zinc-500">This service keeps no data.</p>}
                {stack.volumes.map((volume) => (
                    <div key={`${volume.service}-${volume.target}`} className="flex flex-wrap gap-3 text-sm">
                        <span className="font-mono">{volume.source}</span>
                        <span className="text-zinc-500">
                            → {volume.service}:{volume.target}
                        </span>
                        <span
                            className={`ml-auto text-xs ${volume.kind === 'named' ? 'text-zinc-500' : 'text-amber-300'}`}
                        >
                            {volumeNote[volume.kind]}
                        </span>
                    </div>
                ))}
            </section>

            <Form
                action={`/services/${service.id}`}
                method="put"
                className="card space-y-3"
                options={{ preserveScroll: true }}
            >
                {({ errors, processing }) => (
                    <>
                        <h2 className="font-medium">Compose file</h2>
                        {stack.error && <p className="text-sm text-red-300">{stack.error}</p>}
                        {stack.warnings.map((warning) => (
                            <p key={warning} className="text-sm text-amber-300">
                                {warning}
                            </p>
                        ))}
                        <textarea
                            name="compose"
                            rows={16}
                            className="input font-mono text-xs"
                            defaultValue={service.compose}
                            spellCheck={false}
                        />
                        {errors.compose && <p className="error whitespace-pre-line">{errors.compose}</p>}
                        <label className="block">
                            <span className="label">Environment (KEY=value per line, stored encrypted)</span>
                            <textarea
                                name="env"
                                rows={4}
                                className="input font-mono text-xs"
                                defaultValue={env}
                                spellCheck={false}
                            />
                            {errors.env && <p className="error">{errors.env}</p>}
                        </label>
                        <button className="btn" disabled={processing}>
                            Save
                        </button>
                    </>
                )}
            </Form>

            <Form
                action={`/services/${service.id}`}
                method="delete"
                className="card space-y-3 border-red-900/60"
                onBefore={() => window.confirm(`Remove ${service.name}?`)}
            >
                {({ processing }) => (
                    <>
                        <h2 className="font-medium">Remove</h2>
                        <p className="text-sm text-zinc-400">
                            Removes the containers and network. Volumes stay unless you tick the box below.
                        </p>
                        <label className="flex items-center gap-2 text-sm">
                            <input type="checkbox" name="volumes" value="1" /> Also delete its named volumes (its data)
                        </label>
                        <label className="flex items-center gap-2 text-sm">
                            <input type="checkbox" name="forget" value="1" /> Only remove it from the hub, touch nothing
                            on the machine
                        </label>
                        <button className="btn-danger" disabled={processing || active}>
                            Remove service
                        </button>
                    </>
                )}
            </Form>
        </AppLayout>
    );
}

function Backups({
    service,
    backups,
    destinations,
    servers,
    hasVolumes,
    active,
}: {
    service: ProjectService;
    backups: Backup[];
    destinations: number;
    servers: Server[];
    hasVolumes: boolean;
    active: boolean;
}) {
    const blocked =
        destinations === 0 ? 'Add an S3 destination first.' : !hasVolumes ? 'No named volumes to back up.' : null;

    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-center gap-2">
                <h2 className="font-medium">Backups</h2>
                <button
                    className="btn ml-auto"
                    disabled={active || blocked !== null}
                    title={blocked ?? undefined}
                    onClick={() => router.post(`/services/${service.id}/backups`, {}, { preserveScroll: true })}
                >
                    Back up now
                </button>
            </div>
            {destinations === 0 && (
                <p className="text-sm text-amber-300">
                    Backups need an S3 destination.{' '}
                    <Link href="/s3" className="underline">
                        Configure one
                    </Link>{' '}
                    to turn them on.
                </p>
            )}
            {destinations === 1 && (
                <p className="text-xs text-zinc-500">
                    Only one destination: if it is lost, so are the backups. A second one gets a copy automatically.
                </p>
            )}

            <Form
                action={`/services/${service.id}/backup-schedule`}
                method="put"
                className="flex flex-wrap items-end gap-2"
                options={{ preserveScroll: true }}
            >
                {({ errors, processing }) => (
                    <>
                        <label className="block">
                            <span className="label">Schedule</span>
                            <select name="schedule" className="input" defaultValue={service.backup_schedule}>
                                <option value="daily">Daily</option>
                                <option value="weekly">Weekly</option>
                                <option value="off">Off</option>
                            </select>
                        </label>
                        <label className="block w-28">
                            <span className="label">Keep</span>
                            <input
                                name="keep"
                                type="number"
                                min={1}
                                max={365}
                                className="input"
                                defaultValue={service.backup_keep}
                            />
                        </label>
                        <button className="btn-ghost" disabled={processing}>
                            Save
                        </button>
                        {(errors.schedule || errors.keep) && <p className="error">{errors.schedule ?? errors.keep}</p>}
                        <p className="w-full text-xs text-zinc-500">
                            Running containers stop while their volumes are copied, then start again; uploads happen
                            after that. Older backups beyond the number kept are deleted from every destination.
                        </p>
                    </>
                )}
            </Form>

            {backups.length === 0 && <p className="text-sm text-zinc-500">No backups yet.</p>}
            {backups.map((backup) => (
                <details key={backup.id} className="border-t border-zinc-800 pt-2 text-sm">
                    <summary className="flex cursor-pointer flex-wrap items-center gap-3">
                        <StatusDot status={backup.status === 'running' ? 'deploying' : backup.status} />
                        <span className="text-zinc-300">{backup.created_at}</span>
                        <span className="text-zinc-500">{backup.trigger}</span>
                        <span className="text-zinc-500">{backup.size}</span>
                        <span className="ml-auto flex gap-2 text-xs">
                            {backup.copies.map((copy) => (
                                <span
                                    key={copy.destination}
                                    title={copy.detail ?? undefined}
                                    className={copy.status === 'failed' ? 'text-red-300' : 'text-zinc-400'}
                                >
                                    {copy.destination}: {copy.status}
                                </span>
                            ))}
                        </span>
                    </summary>
                    <div className="mt-2 space-y-2">
                        <p className="font-mono text-xs text-zinc-500">{backup.volumes.join(', ')}</p>
                        {backup.status === 'succeeded' && (
                            <Form
                                action={`/backups/${backup.id}/restores`}
                                method="post"
                                className="flex flex-wrap items-end gap-2"
                                options={{ preserveScroll: true }}
                                onBefore={() =>
                                    window.confirm(
                                        `Replace ${service.name}'s volumes with this backup? Its current data is overwritten.`,
                                    )
                                }
                            >
                                {({ processing }) => (
                                    <>
                                        <select
                                            name="server"
                                            className="input w-auto"
                                            defaultValue={service.server_id?.toString() ?? 'local'}
                                        >
                                            <option value="local">This machine</option>
                                            {servers.map((s) => (
                                                <option key={s.id} value={s.id}>
                                                    {s.name}
                                                </option>
                                            ))}
                                        </select>
                                        <button className="btn-ghost" disabled={processing || active}>
                                            Restore here
                                        </button>
                                    </>
                                )}
                            </Form>
                        )}
                        <pre className="max-h-64 overflow-auto rounded-lg bg-black p-3 font-mono text-xs whitespace-pre-wrap text-zinc-300">
                            {backup.log ?? 'Waiting…'}
                        </pre>
                    </div>
                </details>
            ))}
        </section>
    );
}
