import { usePoll } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import BackupSettingsDialog from '@/components/projects/BackupSettingsDialog';
import ProjectDialog from '@/components/projects/ProjectDialog';
import ProjectList from '@/components/projects/ProjectList';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import { useLast } from '@/lib/last';
import { isWorking } from '@/lib/workload';
import type { KnownTag, ProjectRow } from '@/types/inventories';

export default function ProjectsIndex({ projects, known_tags }: { projects: ProjectRow[]; known_tags: KnownTag[] }) {
    const [editing, setEditing] = useState<ProjectRow | 'new' | null>(null);
    const [settingBackups, setSettingBackups] = useState<ProjectRow | null>(null);
    const chosen = useLast(settingBackups);
    const active = projects.some(({ services }) => services.some(({ status, busy }) => busy || isWorking(status)));
    const { start, stop } = usePoll(2000, { only: ['projects'] }, { autoStart: false });
    useEffect(() => {
        if (active) start();
        else stop();
    }, [active, start, stop]);

    const create = (
        <Button type="button" icon="add" onClick={() => setEditing('new')}>
            Create project
        </Button>
    );

    return (
        <AppLayout title="Projects">
            <PageHeader
                icon="projects"
                title="Projects"
                description="Each project groups the services and databases of one app."
                actions={
                    projects.length > 0 && (
                        <>
                            <Button variant="ghost" icon="clock" href="/deployments">
                                Deployments
                            </Button>
                            {create}
                        </>
                    )
                }
            />
            <ProjectList
                projects={projects}
                onEdit={setEditing}
                onBackups={setSettingBackups}
                empty={
                    <EmptyState icon="projects" title="No projects yet">
                        <p>Create one to deploy a Compose file, install an app or add a database.</p>
                        <div className="mt-4">{create}</div>
                    </EmptyState>
                }
            />
            <ProjectDialog project={editing} known={known_tags} onClose={() => setEditing(null)} />
            {chosen && (
                <BackupSettingsDialog
                    project={chosen}
                    followers={chosen.backup_followers}
                    open={settingBackups !== null}
                    onClose={() => setSettingBackups(null)}
                />
            )}
        </AppLayout>
    );
}
