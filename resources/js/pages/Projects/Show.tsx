import { router, usePoll } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import CreateServiceDialog from '@/components/projects/CreateServiceDialog';
import BackupSettingsDialog from '@/components/projects/BackupSettingsDialog';
import DatabaseList from '@/components/projects/DatabaseList';
import ProjectDialog from '@/components/projects/ProjectDialog';
import type { EditedProject } from '@/components/projects/ProjectDialog';
import { whyKept } from '@/components/projects/ProjectList';
import ServiceList, { isBusy } from '@/components/projects/ServiceList';
import { isWorking } from '@/lib/workload';
import { TagBadge } from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import Menu, { MenuItem, MenuSeparator } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import { confirm } from '@/lib/confirm';
import type { EngineChoice } from '@/lib/engines';
import type { ProjectBackups } from '@/types/backups';
import type { DatabaseRow, KnownTag, ServiceRow } from '@/types/inventories';

export default function ProjectShow({
    project,
    services,
    databases,
    servers,
    engines,
    known_tags,
    backup_followers,
}: {
    project: EditedProject & ProjectBackups;
    services: ServiceRow[];
    databases: DatabaseRow[];
    servers: { uuid: string; name: string }[];
    engines: EngineChoice[];
    known_tags: KnownTag[];
    /** How many good backups each service has that follows the project's backup settings. */
    backup_followers: number[];
}) {
    const [creating, setCreating] = useState(false);
    const [editing, setEditing] = useState(false);
    const [settingBackups, setSettingBackups] = useState(false);
    const kept = whyKept(services.length, databases.length);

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
    const create = (
        <Button type="button" icon="add" onClick={() => setCreating(true)}>
            Create service
        </Button>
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
                        {services.length > 0 && create}
                        <Menu label={`Actions for ${project.name}`}>
                            {() => (
                                <>
                                    <MenuItem icon="rename" onSelect={() => setEditing(true)}>
                                        Edit details
                                    </MenuItem>
                                    <MenuItem icon="backups" onSelect={() => setSettingBackups(true)}>
                                        Backup settings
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
                        <EmptyState icon="services" title="No services yet">
                            <p>A service is one Compose file: your app and, if it needs one, its database.</p>
                            <div className="mt-4">{create}</div>
                        </EmptyState>
                    }
                />
            </section>
            {databases.length > 0 && <DatabaseList databases={databases} engines={engines} />}

            <CreateServiceDialog
                project={project.uuid}
                servers={servers}
                open={creating}
                onClose={() => setCreating(false)}
            />
            <ProjectDialog project={editing ? project : null} known={known_tags} onClose={() => setEditing(false)} />
            <BackupSettingsDialog
                project={project}
                followers={backup_followers}
                open={settingBackups}
                onClose={() => setSettingBackups(false)}
            />
        </AppLayout>
    );
}
