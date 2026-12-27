import { router, usePoll } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import CreateServiceDialog from '@/components/projects/CreateServiceDialog';
import type { ServiceSource } from '@/components/projects/CreateServiceDialog';
import DatabaseList from '@/components/projects/DatabaseList';
import ProjectDialog from '@/components/projects/ProjectDialog';
import type { EditedProject } from '@/components/projects/ProjectDialog';
import { whyKept } from '@/components/projects/ProjectList';
import ServiceList, { isBusy } from '@/components/projects/ServiceList';
import { isWorking } from '@/lib/workload';
import { TagBadge } from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import Icon from '@/components/ui/Icon';
import Menu, { MenuItem, MenuSeparator } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import { confirm } from '@/lib/confirm';
import type { EngineChoice } from '@/lib/engines';
import type { GitProvider } from '@/types';
import type { DatabaseRow, KnownTag, ServiceRow } from '@/types/inventories';

export default function ProjectShow({
    project,
    services,
    databases,
    servers,
    git_providers,
    engines,
    known_tags,
}: {
    project: EditedProject;
    services: ServiceRow[];
    databases: DatabaseRow[];
    servers: { uuid: string; name: string }[];
    git_providers: Pick<GitProvider, 'uuid' | 'name'>[];
    engines: EngineChoice[];
    known_tags: KnownTag[];
}) {
    const [creating, setCreating] = useState<ServiceSource | null>(null);
    const [editing, setEditing] = useState(false);
    const kept = whyKept(services.length, databases.length);
    const hasGit = git_providers.length > 0;

    const active = services.some(isBusy) || databases.some(({ status }) => isWorking(status));
    const { start, stop } = usePoll(2000, { only: ['services', 'databases'] }, { autoStart: false });
    useEffect(() => {
        if (active) start();
        else stop();
    }, [active, start, stop]);

    const remove = async () => {
        const question = `Delete the project ${project.name}? It is empty, so nothing stops running.`;
        if (await confirm(question, { action: 'Delete' })) router.delete(`/projects/${project.uuid}`);
    };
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
            {() => (
                <>
                    <MenuItem icon="code" hint="Paste a docker-compose.yml" onSelect={() => setCreating('compose')}>
                        Compose file
                    </MenuItem>
                    <MenuItem
                        icon="git"
                        hint={hasGit ? 'Deploy from a repository' : 'Connect a Git account first'}
                        {...(hasGit ? { onSelect: () => setCreating('git') } : { href: '/git' })}
                    >
                        Git repository
                    </MenuItem>
                </>
            )}
        </Menu>
    );

    return (
        <AppLayout title={project.name} crumbs={[{ label: project.name }]}>
            <PageHeader
                icon="projects"
                look={project}
                title={project.name}
                description={
                    (project.summary || project.tags.length > 0) && (
                        <>
                            {project.summary && <p className="wrap-anywhere">{project.summary}</p>}
                            {project.tags.length > 0 && (
                                <span className="flex flex-wrap gap-1.5 pt-1">
                                    {project.tags.map((tag) => (
                                        <TagBadge key={tag} name={tag} />
                                    ))}
                                </span>
                            )}
                        </>
                    )
                }
                actions={
                    <>
                        {services.length > 0 && createMenu}
                        <Menu label={`Actions for ${project.name}`}>
                            {() => (
                                <>
                                    <MenuItem icon="rename" onSelect={() => setEditing(true)}>
                                        Edit details
                                    </MenuItem>
                                    <MenuSeparator />
                                    <MenuItem
                                        icon="delete"
                                        danger
                                        disabled={kept !== null}
                                        hint={kept ?? undefined}
                                        onSelect={() => void remove()}
                                    >
                                        Delete project
                                    </MenuItem>
                                </>
                            )}
                        </Menu>
                    </>
                }
            />

            <section className="space-y-3">
                <h2 className="text-base font-medium">Services</h2>
                <ServiceList
                    services={services}
                    engines={engines}
                    empty={
                        <EmptyState icon="containers" title="No services yet">
                            <p>A service is one Compose file: your app and, if it needs one, its database.</p>
                            <div className="mt-4 flex flex-wrap justify-center gap-2">
                                <Button type="button" icon="code" onClick={() => setCreating('compose')}>
                                    Paste a Compose file
                                </Button>
                                <Button
                                    type="button"
                                    variant="ghost"
                                    icon="git"
                                    {...(hasGit ? { onClick: () => setCreating('git') } : { href: '/git' })}
                                >
                                    {hasGit ? 'From a Git repository' : 'Connect Git'}
                                </Button>
                            </div>
                        </EmptyState>
                    }
                />
            </section>
            {databases.length > 0 && <DatabaseList databases={databases} engines={engines} />}

            <CreateServiceDialog
                project={project.uuid}
                source={creating}
                servers={servers}
                gitProviders={git_providers}
                onClose={() => setCreating(null)}
            />
            <ProjectDialog project={editing ? project : null} known={known_tags} onClose={() => setEditing(false)} />
        </AppLayout>
    );
}
