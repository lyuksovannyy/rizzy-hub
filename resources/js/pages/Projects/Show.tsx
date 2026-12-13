import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import GitSourceFields from '@/components/GitSourceFields';
import StatusDot from '@/components/StatusDot';
import { TagBadge } from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import CodeEditor from '@/components/ui/CodeEditor';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import type { Database, GitProvider, Project, ProjectService, Server } from '@/types';
import { confirm } from '@/lib/confirm';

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

interface CatalogApp {
    key: string;
    name: string;
    summary: string;
    first_login: string;
}

interface ProxyOption {
    uuid: string;
    server: string | null;
}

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
    catalog,
    proxies,
}: {
    project: Project;
    services: ProjectService[];
    databases: Database[];
    servers: Server[];
    engines: EngineOption[];
    git_providers: Pick<GitProvider, 'uuid' | 'name'>[];
    catalog: CatalogApp[];
    proxies: ProxyOption[];
}) {
    const [fromGit, setFromGit] = useState(false);
    const [engine, setEngine] = useState(engines[0]?.key ?? 'mariadb');
    const [appKey, setAppKey] = useState(catalog[0]?.key ?? '');
    const chosen = catalog.find((app) => app.key === appKey);
    const defaultVersion = engines.find((e) => e.key === engine)?.version ?? '';

    return (
        <AppLayout title={project.name}>
            <Link href="/projects" className="-mb-3 inline-block text-sm whitespace-nowrap text-fg-muted hover:text-fg">
                ← Projects
            </Link>
            <PageHeader
                icon="projects"
                title={project.name}
                description={
                    project.tags.length > 0 && (
                        <span className="flex flex-wrap gap-1.5 pt-1">
                            {project.tags.map((tag) => (
                                <TagBadge key={tag} name={tag} />
                            ))}
                        </span>
                    )
                }
                actions={
                    <Button
                        variant="ghost"
                        icon="delete"
                        onClick={() =>
                            void confirm(`Delete the project ${project.name}?`).then(
                                (yes) => yes && router.delete(`/projects/${project.uuid}`),
                            )
                        }
                    >
                        Delete project
                    </Button>
                }
            />

            <div className="grid gap-6 xl:grid-cols-[3fr_2fr]">
                <div className="space-y-2">
                    {services.length === 0 && <p className="text-sm text-fg-subtle">No services yet.</p>}
                    {services.map((service) => (
                        <Link
                            key={service.uuid}
                            href={`/services/${service.uuid}`}
                            className="card flex items-start gap-3 hover:border-accent-ink/50"
                        >
                            <span className="pt-2">
                                <StatusDot status={service.status} />
                            </span>
                            <span className="min-w-0 flex-1">
                                <span className="block font-medium break-words">{service.name}</span>
                                <span className="block font-mono text-xs break-all text-fg-subtle">
                                    {service.app_name}
                                </span>
                            </span>
                            <span className="max-w-[40%] shrink-0 text-right text-xs break-words text-fg-subtle">
                                <span className="block text-fg-muted">{service.status}</span>
                                {service.server?.name ?? 'this machine'}
                            </span>
                        </Link>
                    ))}

                    <h2 className="pt-4 font-medium">Databases</h2>
                    {databases.length === 0 && <p className="text-sm text-fg-subtle">No databases yet.</p>}
                    {databases.map((database) => (
                        <Link
                            key={database.uuid}
                            href={`/databases/${database.uuid}`}
                            className="card flex items-start gap-3 hover:border-accent-ink/50"
                        >
                            <span className="pt-2">
                                <StatusDot status={database.status} />
                            </span>
                            <span className="min-w-0 flex-1">
                                <span className="block font-medium break-words">{database.name}</span>
                                <span className="block text-xs text-fg-subtle">
                                    {database.engine} {database.version}
                                </span>
                            </span>
                            <span className="max-w-[40%] shrink-0 text-right text-xs break-words text-fg-subtle">
                                <span className="block text-fg-muted">{database.status}</span>
                                {database.service_id ? 'in a service' : (database.server?.name ?? 'this machine')}
                            </span>
                        </Link>
                    ))}
                </div>

                <div className="space-y-6">
                    <Form action={`/projects/${project.uuid}/installs`} method="post" className="card space-y-3">
                        {({ errors, processing }) => (
                            <>
                                <h2 className="font-medium">Install an app</h2>
                                <div className="grid grid-cols-3 gap-2">
                                    {catalog.map((app) => (
                                        <label
                                            key={app.key}
                                            className={`cursor-pointer rounded border px-2 py-1.5 text-center text-sm ${
                                                app.key === appKey
                                                    ? 'border-accent-ink/50 text-fg'
                                                    : 'border-line text-fg-muted hover:border-line-strong'
                                            }`}
                                        >
                                            <input
                                                type="radio"
                                                name="app"
                                                value={app.key}
                                                checked={app.key === appKey}
                                                onChange={() => setAppKey(app.key)}
                                                className="sr-only"
                                            />
                                            {app.name}
                                        </label>
                                    ))}
                                </div>
                                {errors.app && <p className="error">{errors.app}</p>}
                                {chosen && <p className="text-xs text-fg-subtle">{chosen.summary}</p>}
                                <label className="block">
                                    <span className="label">Server</span>
                                    <select name="server" className="input" defaultValue="local">
                                        <option value="local">This machine</option>
                                        {servers.map((server) => (
                                            <option key={server.uuid} value={server.uuid}>
                                                {server.name} ({server.status})
                                            </option>
                                        ))}
                                    </select>
                                    {errors.server && <p className="error">{errors.server}</p>}
                                </label>
                                {proxies.length > 0 && (
                                    <div className="grid grid-cols-[3fr_2fr] gap-3">
                                        <Field
                                            label="Domain (optional)"
                                            name="hostname"
                                            placeholder={`${appKey}.example.com`}
                                            error={errors.hostname}
                                        />
                                        <label className="block">
                                            <span className="label">Proxy</span>
                                            <select name="proxy" className="input">
                                                {proxies.map((proxy) => (
                                                    <option key={proxy.uuid} value={proxy.uuid}>
                                                        {proxy.server ?? `#${proxy.uuid}`}
                                                    </option>
                                                ))}
                                            </select>
                                            {errors.proxy && <p className="error">{errors.proxy}</p>}
                                        </label>
                                    </div>
                                )}
                                <p className="text-xs text-fg-subtle">
                                    Pinned images and fresh secrets. On a server the app listens only on its WireGuard
                                    address; its database is dumped with the daily backups. {chosen?.first_login}
                                </p>
                                <button className="btn w-full" disabled={processing || !chosen}>
                                    Install {chosen?.name}
                                </button>
                            </>
                        )}
                    </Form>

                    <Form
                        action={`/projects/${project.uuid}/services`}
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
                                            <option key={server.uuid} value={server.uuid}>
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
                                    <p className="text-sm text-fg-subtle">
                                        <Link href="/git" className="text-accent-ink hover:underline">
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
                                        <CodeEditor name="compose" language="yaml" rows={12} defaultValue={example} />
                                        {errors.compose && (
                                            <p className="error whitespace-pre-line">{errors.compose}</p>
                                        )}
                                    </label>
                                )}
                                <label className="block">
                                    <span className="label">Environment (KEY=value per line, fills ${'{VAR}'})</span>
                                    <CodeEditor name="env" language="ini" rows={3} defaultValue="" />
                                    {errors.env && <p className="error">{errors.env}</p>}
                                </label>
                                <p className="text-xs text-fg-subtle">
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
                        action={`/projects/${project.uuid}/databases`}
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
                                            <option key={server.uuid} value={server.uuid}>
                                                {server.name} ({server.status})
                                            </option>
                                        ))}
                                    </select>
                                    {errors.server && <p className="error">{errors.server}</p>}
                                </label>
                                <p className="text-xs text-fg-subtle">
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
