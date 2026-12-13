import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import GitSourceFields from '@/components/GitSourceFields';
import StatusDot from '@/components/StatusDot';
import AppLayout from '@/layouts/AppLayout';
import type { Database, GitProvider, Project, ProjectService, Server } from '@/types';

const example = `services:
  web:
    image: docker.io/library/nginx:1.27
    ports:
      - "8080:80"
    volumes:
      - site:/usr/share/nginx/html
volumes:
  site:
`;

interface EngineOption {
    key: string;
    label: string;
    version: string;
}

export default function ProjectShow({
    project,
    services,
    databases,
    servers,
    engines,
    git_providers,
}: {
    project: Project;
    services: ProjectService[];
    databases: Database[];
    servers: Server[];
    engines: EngineOption[];
    git_providers: Pick<GitProvider, 'id' | 'name'>[];
}) {
    const [fromGit, setFromGit] = useState(false);
    const [engine, setEngine] = useState(engines[0]?.key ?? 'mariadb');
    const defaultVersion = engines.find((e) => e.key === engine)?.version ?? '';

    return (
        <AppLayout title={project.name}>
            <div className="flex items-center gap-3">
                <Link href="/projects" className="text-sm text-zinc-400 hover:text-white">
                    ← Projects
                </Link>
                <h1 className="text-xl font-semibold">{project.name}</h1>
                <button
                    className="btn-ghost ml-auto"
                    onClick={() =>
                        window.confirm(`Delete the project ${project.name}?`) &&
                        router.delete(`/projects/${project.id}`)
                    }
                >
                    Delete project
                </button>
            </div>

            <div className="grid gap-6 md:grid-cols-[3fr_2fr]">
                <div className="space-y-2">
                    {services.length === 0 && <p className="text-sm text-zinc-500">No services yet.</p>}
                    {services.map((service) => (
                        <Link
                            key={service.id}
                            href={`/services/${service.id}`}
                            className="card flex items-center gap-3 hover:border-emerald-700"
                        >
                            <StatusDot status={service.status} />
                            <span className="font-medium">{service.name}</span>
                            <span className="font-mono text-xs text-zinc-500">{service.app_name}</span>
                            <span className="ml-auto text-xs text-zinc-500">
                                {service.server?.name ?? 'this machine'} · {service.status}
                            </span>
                        </Link>
                    ))}

                    <h2 className="pt-4 font-medium">Databases</h2>
                    {databases.length === 0 && <p className="text-sm text-zinc-500">No databases yet.</p>}
                    {databases.map((database) => (
                        <Link
                            key={database.id}
                            href={`/databases/${database.id}`}
                            className="card flex items-center gap-3 hover:border-emerald-700"
                        >
                            <StatusDot status={database.status} />
                            <span className="font-medium">{database.name}</span>
                            <span className="text-xs text-zinc-500">
                                {database.engine} {database.version}
                            </span>
                            <span className="ml-auto text-xs text-zinc-500">
                                {database.service_id ? 'in a service' : (database.server?.name ?? 'this machine')} ·{' '}
                                {database.status}
                            </span>
                        </Link>
                    ))}
                </div>

                <div className="space-y-6">
                    <Form
                        action={`/projects/${project.id}/services`}
                        method="post"
                        className="card space-y-3"
                        resetOnSuccess
                    >
                        {({ errors, processing }) => (
                            <>
                                <h2 className="font-medium">Add a service</h2>
                                <Field label="Name" name="name" placeholder="Blog" error={errors.name} />
                                <label className="block">
                                    <span className="label">Server</span>
                                    <select name="server" className="input" defaultValue="local">
                                        <option value="local">This machine</option>
                                        {servers.map((server) => (
                                            <option key={server.id} value={server.id}>
                                                {server.name} ({server.status})
                                            </option>
                                        ))}
                                    </select>
                                    {errors.server && <p className="error">{errors.server}</p>}
                                </label>
                                <div className="flex gap-1 text-sm">
                                    <button
                                        type="button"
                                        className={fromGit ? 'btn-ghost' : 'btn'}
                                        onClick={() => setFromGit(false)}
                                    >
                                        Paste Compose
                                    </button>
                                    <button
                                        type="button"
                                        className={fromGit ? 'btn' : 'btn-ghost'}
                                        onClick={() => setFromGit(true)}
                                    >
                                        From Git
                                    </button>
                                </div>
                                {fromGit && git_providers.length === 0 && (
                                    <p className="text-sm text-zinc-500">
                                        <Link href="/git" className="text-emerald-400 hover:underline">
                                            Connect a Git account
                                        </Link>{' '}
                                        first.
                                    </p>
                                )}
                                {fromGit && git_providers.length > 0 && (
                                    <GitSourceFields providers={git_providers} errors={errors} />
                                )}
                                {!fromGit && (
                                    <label className="block">
                                        <span className="label">Compose file</span>
                                        <textarea
                                            name="compose"
                                            rows={12}
                                            className="input font-mono text-xs"
                                            defaultValue={example}
                                            spellCheck={false}
                                        />
                                        {errors.compose && (
                                            <p className="error whitespace-pre-line">{errors.compose}</p>
                                        )}
                                    </label>
                                )}
                                <label className="block">
                                    <span className="label">Environment (KEY=value per line, fills ${'{VAR}'})</span>
                                    <textarea
                                        name="env"
                                        rows={3}
                                        className="input font-mono text-xs"
                                        spellCheck={false}
                                        placeholder="DB_PASSWORD=change-me"
                                    />
                                    {errors.env && <p className="error">{errors.env}</p>}
                                </label>
                                <p className="text-xs text-zinc-500">
                                    Deployed with Podman only, one container per Compose service on a network of its
                                    own. Images only: <code>build</code> isn&apos;t supported yet. From Git, every
                                    deploy fetches the Compose file from the branch again.
                                </p>
                                <button className="btn w-full" disabled={processing}>
                                    Add service
                                </button>
                            </>
                        )}
                    </Form>

                    <Form
                        action={`/projects/${project.id}/databases`}
                        method="post"
                        className="card space-y-3"
                        resetOnSuccess
                    >
                        {({ errors, processing }) => (
                            <>
                                <h2 className="font-medium">Add a database</h2>
                                <Field label="Name" name="name" placeholder="main" error={errors.name} />
                                <div className="grid grid-cols-2 gap-3">
                                    <label className="block">
                                        <span className="label">Engine</span>
                                        <select
                                            name="engine"
                                            className="input"
                                            value={engine}
                                            onChange={(e) => setEngine(e.target.value)}
                                        >
                                            {engines.map((option) => (
                                                <option key={option.key} value={option.key}>
                                                    {option.label}
                                                </option>
                                            ))}
                                        </select>
                                        {errors.engine && <p className="error">{errors.engine}</p>}
                                    </label>
                                    <Field
                                        key={engine}
                                        label="Version"
                                        name="version"
                                        defaultValue={defaultVersion}
                                        error={errors.version}
                                    />
                                </div>
                                <label className="block">
                                    <span className="label">Server</span>
                                    <select name="server" className="input" defaultValue="local">
                                        <option value="local">This machine</option>
                                        {servers.map((server) => (
                                            <option key={server.id} value={server.id}>
                                                {server.name} ({server.status})
                                            </option>
                                        ))}
                                    </select>
                                    {errors.server && <p className="error">{errors.server}</p>}
                                </label>
                                <p className="text-xs text-zinc-500">
                                    Credentials are generated and stored encrypted. Services in this project get{' '}
                                    <code>${'{DB_NAME_URL}'}</code> and friends; on a remote server the database also
                                    listens on its WireGuard address for other servers.
                                </p>
                                <button className="btn w-full" disabled={processing}>
                                    Add database
                                </button>
                            </>
                        )}
                    </Form>
                </div>
            </div>
        </AppLayout>
    );
}
