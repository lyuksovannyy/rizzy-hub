import { Form, Link, router } from '@inertiajs/react';
import type { CSSProperties } from 'react';
import { useState } from 'react';

import Field from '@/components/Field';
import GitSourceFields from '@/components/GitSourceFields';
import StatusDot, { statusLabel } from '@/components/StatusDot';
import Badge, { TagBadge } from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import CodeEditor from '@/components/ui/CodeEditor';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import Icon from '@/components/ui/Icon';
import Menu, { MenuItem } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import { confirm } from '@/lib/confirm';
import { timeAgo } from '@/lib/time';
import type { Database, GitProvider, Project, ProjectService, Server } from '@/types';
import Pagination, { usePagination } from '@/components/ui/Pagination';

type Source = 'compose' | 'git';

type ServiceRow = ProjectService & { databases: Pick<Database, 'uuid' | 'engine' | 'version'>[] };

const engineLabel: Record<Database['engine'], string> = {
    postgres: 'PostgreSQL',
    mariadb: 'MariaDB',
    mysql: 'MySQL',
    mongodb: 'MongoDB',
};

export default function ProjectShow({
    project,
    services,
    databases,
    servers,
    git_providers,
}: {
    project: Project;
    services: ServiceRow[];
    databases: Database[];
    servers: Server[];
    git_providers: Pick<GitProvider, 'uuid' | 'name'>[];
}) {
    const [creating, setCreating] = useState<Source | null>(null);
    const servicePage = usePagination(services, 'project-services');
    const databasePage = usePagination(databases, 'project-databases');

    const createMenu = (
        <Menu
            label="Create service"
            primary
            trigger={
                <span className="flex items-center gap-2">
                    <Icon name="add" />
                    Create service
                    <Icon name="chevron" size={14} />
                </span>
            }
        >
            {(close) => (
                <>
                    <MenuItem
                        icon="code"
                        hint="Paste a docker-compose.yml"
                        onSelect={() => {
                            close();
                            setCreating('compose');
                        }}
                    >
                        Compose file
                    </MenuItem>
                    <MenuItem
                        icon="git"
                        hint={git_providers.length > 0 ? 'Deploy from a repository' : 'Connect a Git account first'}
                        onSelect={() => {
                            close();
                            if (git_providers.length > 0) {
                                setCreating('git');
                            } else {
                                router.visit('/git');
                            }
                        }}
                    >
                        Git repository
                    </MenuItem>
                </>
            )}
        </Menu>
    );

    return (
        <AppLayout title={project.name}>
            <PageHeader
                back={{ href: '/projects', label: 'Projects' }}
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
                    <>
                        {services.length > 0 && createMenu}
                        <Menu label={`Actions for ${project.name}`}>
                            {(close) => (
                                <MenuItem
                                    icon="delete"
                                    danger
                                    onSelect={() => {
                                        close();
                                        void confirm(`Delete the project ${project.name}?`, {
                                            action: 'Delete',
                                        }).then((yes) => yes && router.delete(`/projects/${project.uuid}`));
                                    }}
                                >
                                    Delete project
                                </MenuItem>
                            )}
                        </Menu>
                    </>
                }
            />

            {services.length === 0 ? (
                <EmptyState icon="containers" title="No services yet">
                    <p>A service is one Compose file: your app and, if it needs one, its database.</p>
                    <div className="flex flex-wrap justify-center gap-2 pt-4">
                        <Button icon="code" onClick={() => setCreating('compose')}>
                            Paste a Compose file
                        </Button>
                        <Button
                            variant="ghost"
                            icon="git"
                            {...(git_providers.length > 0 ? { onClick: () => setCreating('git') } : { href: '/git' })}
                        >
                            {git_providers.length > 0 ? 'From a Git repository' : 'Connect Git'}
                        </Button>
                    </div>
                </EmptyState>
            ) : (
                <>
                    <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
                        {servicePage.items.map((service, index) => (
                            <ServiceCard key={service.uuid} service={service} delay={Math.min(index, 8) * 30} />
                        ))}
                    </div>
                    <Pagination state={servicePage} label="Services" />
                </>
            )}

            {databases.length > 0 && (
                <section className="space-y-3">
                    <div>
                        <h2 className="font-medium">Databases</h2>
                        <p className="text-sm text-fg-muted">
                            Run by the hub on their own; every service in this project gets their <code>DB_*</code>{' '}
                            variables. New databases go inside a service&apos;s Compose file.
                        </p>
                    </div>
                    <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
                        {databasePage.items.map((database) => (
                            <Link
                                key={database.uuid}
                                href={`/databases/${database.uuid}`}
                                className="card card-interactive flex items-center gap-3 p-4"
                            >
                                <Icon name="backups" size={20} className="text-fg-muted" />
                                <span className="min-w-0 flex-1">
                                    <span className="block truncate font-medium" title={database.name}>
                                        {database.name}
                                    </span>
                                    <span className="block text-xs text-fg-subtle">
                                        {database.engine} {database.version} · {database.server?.name ?? 'this machine'}
                                    </span>
                                </span>
                                <StatusDot status={database.status} />
                            </Link>
                        ))}
                    </div>
                    <Pagination state={databasePage} label="Databases" />
                </section>
            )}

            <CreateServiceDialog
                project={project}
                source={creating}
                servers={servers}
                gitProviders={git_providers}
                onClose={() => setCreating(null)}
            />
        </AppLayout>
    );
}

function ServiceCard({ service, delay }: { service: ServiceRow; delay: number }) {
    return (
        <Link
            href={`/services/${service.uuid}`}
            className="card card-interactive flex min-h-36 animate-enter flex-col gap-3 p-5"
            style={{ animationDelay: `${delay}ms` } as CSSProperties}
        >
            <div className="flex items-start gap-2">
                <Icon name={service.repository ? 'git' : 'containers'} className="mt-0.5 text-fg-muted" />
                <span className="min-w-0 flex-1">
                    <span className="block truncate font-medium" title={service.name}>
                        {service.name}
                    </span>
                    <span className="block truncate text-xs text-fg-subtle" title={service.repository ?? undefined}>
                        {service.repository ?? 'Compose file'}
                    </span>
                </span>
                {service.databases.map((database) => (
                    <Badge key={database.uuid}>{engineLabel[database.engine]}</Badge>
                ))}
            </div>
            <div className="mt-auto flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-fg-subtle">
                <StatusDot status={service.status} />
                <span className="text-fg-muted">{statusLabel(service.status)}</span>
                <span className="ml-auto flex min-w-0 items-center gap-1">
                    <Icon name={service.server ? 'servers' : 'system'} size={12} />
                    <span className="truncate">{service.server?.name ?? 'This machine'}</span>
                </span>
                <span className="w-full" title={new Date(service.created_at).toLocaleString()}>
                    Created {timeAgo(service.created_at)}
                </span>
            </div>
        </Link>
    );
}

function CreateServiceDialog({
    project,
    source,
    servers,
    gitProviders,
    onClose,
}: {
    project: Project;
    source: Source | null;
    servers: Server[];
    gitProviders: Pick<GitProvider, 'uuid' | 'name'>[];
    onClose: () => void;
}) {
    return (
        <Dialog
            open={source !== null}
            onClose={onClose}
            title={source === 'git' ? 'Service from a Git repository' : 'Service from a Compose file'}
            wide={source === 'compose'}
        >
            {source && (
                <Form key={source} action={`/projects/${project.uuid}/services`} method="post" className="space-y-3">
                    {({ errors, processing }) => (
                        <>
                            <div className={`grid gap-3 ${servers.length > 0 ? 'sm:grid-cols-2' : ''}`}>
                                <Field label="Name" name="name" placeholder="Blog" maxLength={60} error={errors.name} />
                                {servers.length > 0 ? (
                                    <label className="block">
                                        <span className="label">Runs on</span>
                                        <select name="server" className="input" defaultValue="local">
                                            <option value="local">This machine</option>
                                            {servers.map((server) => (
                                                <option key={server.uuid} value={server.uuid}>
                                                    {server.name}
                                                </option>
                                            ))}
                                        </select>
                                        {errors.server && <p className="error">{errors.server}</p>}
                                    </label>
                                ) : (
                                    <input type="hidden" name="server" value="local" />
                                )}
                            </div>
                            {source === 'git' ? (
                                <GitSourceFields providers={gitProviders} errors={errors} />
                            ) : (
                                <label className="block">
                                    <span className="label">Compose file</span>
                                    <CodeEditor
                                        name="compose"
                                        language="yaml"
                                        rows={14}
                                        placeholder={
                                            'services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports:\n      - "8080:80"'
                                        }
                                    />
                                    {errors.compose && <p className="error whitespace-pre-line">{errors.compose}</p>}
                                </label>
                            )}
                            <p className="text-xs text-fg-subtle">
                                Nothing runs until you deploy. Environment variables, domains and a database can be
                                added on the service page.
                            </p>
                            <div className="flex justify-end gap-2 pt-1">
                                <Button type="button" variant="ghost" onClick={onClose}>
                                    Cancel
                                </Button>
                                <Button disabled={processing}>Create</Button>
                            </div>
                        </>
                    )}
                </Form>
            )}
        </Dialog>
    );
}
