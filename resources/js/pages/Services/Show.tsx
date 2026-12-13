import { Form, Link, router, usePoll } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';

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

interface DomainRow {
    domain: {
        id: number;
        hostname: string;
        protocol: 'http' | 'tcp' | 'udp';
        port: number;
        public_port: number;
        srv_service: string | null;
        proxied: boolean;
    };
    server: string;
    proxy_status: string;
    records: string[];
}

interface ProxyChoice {
    id: number;
    server: string;
    address: string | null;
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
    domains,
    proxies,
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
    domains: DomainRow[];
    proxies: ProxyChoice[];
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

            <Domains service={service} domains={domains} proxies={proxies} />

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

function Domains({
    service,
    domains,
    proxies,
}: {
    service: ProjectService;
    domains: DomainRow[];
    proxies: ProxyChoice[];
}) {
    const [protocol, setProtocol] = useState<'http' | 'tcp' | 'udp'>('http');
    const raw = protocol !== 'http';

    return (
        <section className="card space-y-3">
            <h2 className="font-medium">Domains</h2>
            {domains.length === 0 && <p className="text-sm text-zinc-500">No domains yet.</p>}
            {domains.map(({ domain, server, proxy_status, records }) => (
                <div key={domain.id} className="flex flex-wrap items-center gap-3 text-sm">
                    <StatusDot status={proxy_status} />
                    {domain.protocol !== 'http' ? (
                        <span className="font-mono">
                            {domain.hostname}:{domain.public_port}
                        </span>
                    ) : (
                        <a
                            href={`https://${domain.hostname}`}
                            target="_blank"
                            rel="noreferrer"
                            className="font-mono text-emerald-400 hover:underline"
                        >
                            https://{domain.hostname}
                        </a>
                    )}
                    <span className="text-zinc-500">
                        {domain.protocol.toUpperCase()} → port {domain.port} via {server}
                        {domain.proxied && ', Cloudflare proxied'}
                    </span>
                    <span className="text-xs text-zinc-500">
                        {records.length > 0 ? `DNS: ${records.join(', ')}` : 'DNS managed by you'}
                    </span>
                    <button
                        className="ml-auto text-xs text-red-300 hover:underline"
                        onClick={() =>
                            window.confirm(`Remove ${domain.hostname}?`) &&
                            router.delete(`/service-domains/${domain.id}`, { preserveScroll: true })
                        }
                    >
                        Remove
                    </button>
                </div>
            ))}

            {proxies.length === 0 ? (
                <p className="text-sm text-zinc-500">
                    Install a reverse proxy on a server first (Servers → a server with open ports 80 and 443).
                </p>
            ) : (
                <Form
                    action={`/services/${service.id}/domains`}
                    method="post"
                    resetOnSuccess
                    options={{ preserveScroll: true }}
                    className="grid gap-3 border-t border-zinc-800 pt-3 sm:grid-cols-6"
                >
                    {({ errors, processing }) => (
                        <>
                            <label className="sm:col-span-2">
                                <span className="label">Hostname</span>
                                <input name="hostname" className="input" placeholder="web.example.com" required />
                                {errors.hostname && <p className="error">{errors.hostname}</p>}
                            </label>
                            <label>
                                <span className="label">Type</span>
                                <select
                                    name="protocol"
                                    className="input"
                                    value={protocol}
                                    onChange={(e) => setProtocol(e.target.value as 'http' | 'tcp' | 'udp')}
                                >
                                    <option value="http">HTTPS</option>
                                    <option value="tcp">Raw TCP</option>
                                    <option value="udp">Raw UDP</option>
                                </select>
                            </label>
                            <label>
                                <span className="label">Service port</span>
                                <input name="port" type="number" min={1} max={65535} className="input" required />
                                {errors.port && <p className="error">{errors.port}</p>}
                            </label>
                            <label className="sm:col-span-2">
                                <span className="label">Proxy</span>
                                <select name="proxy" className="input">
                                    {proxies.map((proxy) => (
                                        <option key={proxy.id} value={proxy.id}>
                                            {proxy.server}
                                            {proxy.address ? ` (${proxy.address})` : ''}
                                        </option>
                                    ))}
                                </select>
                                {errors.proxy && <p className="error">{errors.proxy}</p>}
                            </label>
                            {raw ? (
                                <>
                                    <label>
                                        <span className="label">Public port</span>
                                        <input
                                            name="public_port"
                                            type="number"
                                            min={80}
                                            max={65535}
                                            className="input"
                                            placeholder="same"
                                        />
                                        {errors.public_port && <p className="error">{errors.public_port}</p>}
                                    </label>
                                    <label className="sm:col-span-2">
                                        <span className="label">SRV service (optional)</span>
                                        <input name="srv_service" className="input" placeholder="minecraft" />
                                        {errors.srv_service && <p className="error">{errors.srv_service}</p>}
                                    </label>
                                </>
                            ) : (
                                <label className="flex items-center gap-2 text-sm sm:col-span-3">
                                    <input type="checkbox" name="proxied" value="1" /> Cloudflare proxy (set SSL to Full
                                    (strict))
                                </label>
                            )}
                            <p className="text-xs text-zinc-500 sm:col-span-6">
                                Service port is the port the service publishes on its server (8080 for
                                &quot;8080:80&quot;).{' '}
                                {raw
                                    ? 'Raw ports skip TLS and are never Cloudflare proxied.'
                                    : 'The certificate is issued and renewed by the proxy.'}
                            </p>
                            <div className="sm:col-span-6">
                                <button className="btn" disabled={processing}>
                                    {processing ? 'Attaching…' : 'Attach domain'}
                                </button>
                            </div>
                        </>
                    )}
                </Form>
            )}
        </section>
    );
}
