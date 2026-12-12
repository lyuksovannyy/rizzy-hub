import { Form, Link, router, usePoll } from '@inertiajs/react';
import { useEffect, useRef } from 'react';

import StatusDot from '@/components/StatusDot';
import AppLayout from '@/layouts/AppLayout';
import type { Container, Deployment, Project, ProjectService, Server, Volume, VolumeKind } from '@/types';

interface DetectedDatabase {
    service: string;
    engine: string;
    database_id: number | null;
}

interface StackInfo {
    volumes: Volume[];
    warnings: string[];
    error: string | null;
}

const volumeNote: Record<VolumeKind, string> = {
    named: 'owned by this service, will be backed up',
    external: 'shared, not owned by this service',
    bind: 'host path, never backed up',
};

export default function ServiceShow({
    service,
    project,
    server,
    target,
    env,
    stack,
    detected,
    variables,
    deployments,
    containers,
}: {
    service: ProjectService;
    project: Project;
    server: Server | null;
    target: string;
    env: string;
    stack: StackInfo;
    detected: DetectedDatabase[];
    variables: string[];
    deployments: Deployment[];
    containers: { list: Container[]; error: string | null };
}) {
    const active = deployments.some((d) => d.status === 'queued' || d.status === 'running');
    const { start, stop } = usePoll(1500, { only: ['service', 'deployments'] }, { autoStart: false });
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
                            className={`ml-auto text-xs ${volume.kind === 'bind' ? 'text-amber-300' : 'text-zinc-500'}`}
                        >
                            {volumeNote[volume.kind]}
                        </span>
                    </div>
                ))}
            </section>

            {detected.length > 0 && (
                <section className="card space-y-2">
                    <h2 className="font-medium">Databases in this file</h2>
                    {detected.map((found) => (
                        <div key={found.service} className="flex flex-wrap items-center gap-3 text-sm">
                            <span className="font-mono">{found.service}</span>
                            <span className="text-zinc-500">{found.engine}</span>
                            {found.database_id ? (
                                <Link
                                    href={`/databases/${found.database_id}`}
                                    className="ml-auto text-xs text-emerald-400 hover:underline"
                                >
                                    Managed: dumps and backups
                                </Link>
                            ) : (
                                <button
                                    className="btn-ghost ml-auto text-xs"
                                    onClick={() =>
                                        router.post(
                                            `/services/${service.id}/databases`,
                                            { name: found.service },
                                            { preserveScroll: true },
                                        )
                                    }
                                >
                                    Manage it (dumps for backups)
                                </button>
                            )}
                        </div>
                    ))}
                    <p className="text-xs text-zinc-500">
                        Managing a database here never changes the Compose file. Its volume is then backed up as a dump,
                        which is consistent, rather than as raw files.
                    </p>
                </section>
            )}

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
                        {variables.length > 0 && (
                            <p className="text-xs text-zinc-500">
                                From the project&apos;s databases:{' '}
                                {variables.map((name) => (
                                    <code key={name} className="mr-1">
                                        ${'{'}
                                        {name}
                                        {'}'}
                                    </code>
                                ))}
                            </p>
                        )}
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
