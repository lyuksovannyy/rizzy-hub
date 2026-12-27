import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import MachineName from '@/components/servers/MachineName';
import { TagBadge } from '@/components/ui/Badge';
import EntityIcon from '@/components/ui/EntityIcon';
import FitRow from '@/components/ui/FitRow';
import ListCard from '@/components/ui/list/ListCard';
import Status, { StatusIcon, stateOf } from '@/components/ui/Status';
import StatusCounts from '@/components/ui/StatusCounts';
import Time from '@/components/ui/Time';
import { colorClass } from '@/lib/entityIcon';
import { cn } from '@/lib/utils';
import { byUrgency } from '@/lib/workload';
import type { Machine, ProjectRow } from '@/types/inventories';

type ProjectService = ProjectRow['services'][number];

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
                    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-fg-muted cell-links">
                        {machinesOf(project).map((server) => (
                            <MachineName key={server?.uuid ?? ''} server={server} />
                        ))}
                        <span className="ml-auto whitespace-nowrap">
                            Created <Time value={project.created_at} />
                        </span>
                    </div>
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
            {services.length > 0 && (
                <FitRow
                    items={services}
                    rows={2}
                    keyOf={({ uuid }) => uuid}
                    render={(service) => <ServiceChip service={service} />}
                    label="services"
                />
            )}
        </ListCard>
    );
}

/** A healthy one is its icon and name; any other says how it is, in a word beside the icon. */
function ServiceChip({ service }: { service: ProjectService }) {
    const { name, icon, color, status } = service;
    const state = stateOf(status);

    return (
        <Link
            href={`/services/${service.uuid}`}
            title={name}
            // Above the card's stretched link.
            className="relative z-1 inline-flex max-w-full items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs/5 ring-1 ring-line-strong ring-inset hover:bg-hover pointer-coarse:min-h-11 pointer-coarse:px-3.5"
        >
            <EntityIcon icon={icon} color={color} fallback="services" size={14} />
            {/* One long name must not take the row from the others; behind "+N" there is room for it. */}
            <span
                className={cn(
                    'max-w-44 min-w-0 truncate font-medium in-data-[slot=popover-content]:max-w-none',
                    color ? colorClass[color] : 'text-fg',
                )}
            >
                {name}
            </span>
            {status !== 'running' && (
                <span className="inline-flex shrink-0 items-center gap-1 text-fg-muted">
                    <StatusIcon state={state} />
                    {state.label}
                </span>
            )}
        </Link>
    );
}
