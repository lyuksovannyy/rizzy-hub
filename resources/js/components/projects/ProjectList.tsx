import { Link, router } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { machineName, THIS_MACHINE } from '@/components/servers/MachineName';
import { TagBadge } from '@/components/ui/Badge';
import Icon from '@/components/ui/Icon';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import Status, { statusLabel } from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { usePending } from '@/lib/pending';
import { workloadStatuses } from '@/lib/workload';
import type { ProjectRow } from '@/types/inventories';

const serversOf = (project: ProjectRow) => [...new Set(project.services.map(({ server }) => machineName(server)))];
const plural = (count: number, one: string) => `${count} ${one}${count === 1 ? '' : 's'}`;

/** The states worth a word on a card, worst first; everything else is a count. */
const notable = workloadStatuses.filter((status) => status !== 'running');

function statesOf({ services }: ProjectRow): [string, number][] {
    return notable
        .map((status): [string, number] => [status, services.filter((service) => service.status === status).length])
        .filter(([, count]) => count > 0);
}

/** "3 running", or what isn't. */
function States({ project }: { project: ProjectRow }) {
    if (project.services.length === 0) return <span className="text-fg-muted">No services</span>;
    const states = statesOf(project);
    const running = project.services.length - states.reduce((sum, [, count]) => sum + count, 0);

    return (
        <span className="flex flex-wrap gap-x-3 gap-y-1">
            {running > 0 && <Status value="running" detail={String(running)} />}
            {states.map(([status, count]) => (
                <Status key={status} value={status} detail={String(count)} />
            ))}
        </span>
    );
}

const columns: Column<ProjectRow>[] = [
    {
        id: 'name',
        label: 'Project',
        value: ({ name }) => name,
        visibility: 'required',
        // People look for the thing they deployed, not for the project they once put it in.
        searchable: ({ name, services }) => [name, ...services.map((service) => service.name)].join('\n'),
        sortable: true,
    },
    {
        id: 'tags',
        label: 'Tags',
        value: ({ tags }) => tags,
        filter: { kind: 'multi' },
        searchable: true,
        mobile: 'secondary',
    },
    {
        id: 'status',
        label: 'Status',
        value: ({ services }) => services.map(({ status }) => status),
        cell: (project) => <States project={project} />,
        filter: {
            kind: 'multi',
            options: ['running', ...notable].map((value) => ({ value, label: statusLabel(value) })),
        },
        mobile: 'secondary',
    },
    {
        id: 'services',
        label: 'Services',
        value: ({ services }) => services.length,
        filter: { kind: 'number' },
        sortable: true,
        align: 'end',
    },
    {
        id: 'servers',
        label: 'Servers',
        value: serversOf,
        cell: (project) => serversOf(project).join(', '),
        filter: { kind: 'multi' },
        searchable: true,
    },
    {
        id: 'databases',
        label: 'Separate databases',
        value: ({ databases }) => databases,
        sortable: true,
        align: 'end',
        visibility: 'optIn',
    },
    {
        id: 'created',
        label: 'Created',
        value: ({ created_at }) => created_at,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
    },
    {
        id: 'updated',
        label: 'Changed',
        value: ({ updated_at }) => updated_at,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
        visibility: 'optIn',
    },
];

const firstTags = (projects: ProjectRow[]) =>
    [...new Set(projects.flatMap(({ tags }) => tags.slice(0, 1)))].sort((a, b) => a.localeCompare(b));

/** Whether the tags gather projects. A header over nearly every card would only spread them out. */
function isSorted(projects: ProjectRow[]): boolean {
    const tags = firstTags(projects).length;
    return tags > 1 && projects.filter((project) => project.tags.length > 0).length >= tags * 2;
}

const SEVERAL = 'several';

const groupingsFor = (projects: ProjectRow[]): ListGrouping<ProjectRow>[] => [
    {
        id: 'tag',
        label: 'First tag',
        key: ({ tags }) => tags[0] ?? '',
        // Spelled out so that the ones without a tag come last.
        groups: [...firstTags(projects).map((tag) => ({ key: tag, label: tag })), { key: '', label: 'No tag' }],
    },
    {
        id: 'server',
        label: 'Server',
        key: (project) => {
            const servers = serversOf(project);
            return servers.length > 1 ? SEVERAL : servers.length === 1 ? `on:${servers[0]}` : '';
        },
        groups: [{ key: `on:${THIS_MACHINE}`, label: THIS_MACHINE }],
        format: (key) => (key === SEVERAL ? 'Several machines' : key.replace(/^on:/, '') || 'No services'),
    },
];

/** Every project, as cards or a table. */
export default function ProjectList({
    projects,
    onEdit,
    empty,
}: {
    projects: ProjectRow[];
    onEdit: (project: ProjectRow) => void;
    empty: ReactNode;
}) {
    const [pending, during] = usePending();

    return (
        <DataList
            id="projects"
            label="Projects"
            noun={['project', 'projects']}
            rowId={({ uuid }) => uuid}
            columns={columns}
            groupings={groupingsFor(projects)}
            initial={{ group: isSorted(projects) ? 'tag' : null, sort: [{ id: 'created', desc: true }] }}
            views={['cards', 'table']}
            renderCard={(project, actions) => (
                <ProjectCard project={project} actions={actions} removing={project.uuid in pending} />
            )}
            source={{ kind: 'client', rows: projects }}
            href={({ uuid }) => `/projects/${uuid}`}
            pending={({ uuid }) => pending[uuid] ?? null}
            actions={(project) => ({
                menu: [
                    { label: 'Edit name and tags', icon: 'note', onSelect: () => onEdit(project) },
                    {
                        label: 'Delete',
                        icon: 'delete',
                        danger: true,
                        confirm: `Delete the project ${project.name}? It is empty, so nothing stops running.`,
                        reason: whyKept(project.services.length, project.databases),
                        onSelect: () => router.delete(`/projects/${project.uuid}`, during(project.uuid, 'removing')),
                    },
                ],
            })}
            empty={empty}
        />
    );
}

/** Why a project can't be deleted yet; the server refuses it too. */
export function whyKept(services: number, databases: number): string | null {
    const held = [services > 0 && plural(services, 'service'), databases > 0 && plural(databases, 'database')].filter(
        Boolean,
    );
    return held.length > 0 ? `Remove its ${held.join(' and ')} first.` : null;
}

function ProjectCard({ project, actions, removing }: { project: ProjectRow; actions: ReactNode; removing: boolean }) {
    const servers = serversOf(project);

    return (
        <article className="card card-interactive relative flex h-full flex-col gap-3">
            <div className="flex items-start gap-2">
                <h2 className="min-w-0 flex-1 self-center text-base font-medium wrap-anywhere">
                    {/* The link covers the whole card; the menu sits above it. */}
                    <Link href={`/projects/${project.uuid}`} className="after:absolute after:inset-0">
                        {project.name}
                    </Link>
                </h2>
                <div className="relative z-1 -my-1 -mr-1 shrink-0">{actions}</div>
            </div>
            {removing && (
                <div role="status">
                    <Status value="removing" variant="badge" />
                </div>
            )}
            {project.tags.length > 0 && (
                <div className="flex flex-wrap gap-1.5">
                    {project.tags.map((tag) => (
                        <TagBadge key={tag} name={tag} />
                    ))}
                </div>
            )}
            <div className="mt-auto space-y-2 text-sm">
                <States project={project} />
                <p className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-fg-muted">
                    {servers.length > 0 && (
                        <span className="flex min-w-0 items-start gap-1.5">
                            <Icon name="servers" size={14} className="mt-px shrink-0" />
                            <span className="min-w-0 wrap-anywhere">{servers.join(', ')}</span>
                        </span>
                    )}
                    <span className="ml-auto whitespace-nowrap">
                        Created <Time value={project.created_at} />
                    </span>
                </p>
            </div>
        </article>
    );
}
