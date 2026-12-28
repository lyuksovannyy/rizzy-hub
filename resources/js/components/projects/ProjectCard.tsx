import type { ReactNode } from 'react';

import ServiceChips from '@/components/projects/ServiceChips';
import MachineName from '@/components/servers/MachineName';
import { TagBadge } from '@/components/ui/Badge';
import EntityIcon from '@/components/ui/EntityIcon';
import ListCard from '@/components/ui/list/ListCard';
import Status from '@/components/ui/Status';
import StatusCounts from '@/components/ui/StatusCounts';
import { colorClass } from '@/lib/entityIcon';
import { cn } from '@/lib/utils';
import { byUrgency } from '@/lib/workload';
import type { Machine, ProjectRow } from '@/types/inventories';

/** The machines its services are on, each once. */
export const machinesOf = ({ services }: ProjectRow): Machine[] => [
    ...new Map(services.map(({ server }) => [server?.uuid ?? '', server])).values(),
];

/** A project with what is in it: its services, how they are and where they run. */
export default function ProjectCard({
    project,
    actions,
    pending,
}: {
    project: ProjectRow;
    actions: ReactNode;
    /** What is being done to it, as a status. */
    pending: string | null;
}) {
    // What needs a look must not be behind the "+N".
    const services = [...project.services].sort((a, b) => byUrgency(a) - byUrgency(b));

    return (
        <ListCard
            icon={<EntityIcon icon={project.icon} color={project.color} fallback="projects" size={20} />}
            title={<span className={cn(project.color && colorClass[project.color])}>{project.name}</span>}
            href={`/projects/${project.uuid}`}
            actions={actions}
            footer={
                <div className="space-y-2">
                    {services.length > 0 ? (
                        <StatusCounts services={services} />
                    ) : (
                        <span className="text-fg-muted">No services</span>
                    )}
                    {services.length > 0 && (
                        <div className="tap-links tap-lines flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-fg-muted">
                            {machinesOf(project).map((server) => (
                                <MachineName key={server?.uuid ?? ''} server={server} />
                            ))}
                        </div>
                    )}
                </div>
            }
        >
            {pending && (
                <div role="status">
                    <Status value={pending} variant="badge" />
                </div>
            )}
            {project.summary && (
                <p className="line-clamp-2 wrap-anywhere text-fg-muted" title={project.summary}>
                    {project.summary}
                </p>
            )}
            {project.tags.length > 0 && (
                <div className="flex flex-wrap gap-1.5">
                    {project.tags.map((tag) => (
                        <TagBadge key={tag} name={tag} />
                    ))}
                </div>
            )}
            {services.length > 0 && <ServiceChips services={services} />}
        </ListCard>
    );
}
