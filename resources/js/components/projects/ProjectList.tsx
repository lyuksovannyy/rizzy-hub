import { router } from '@inertiajs/react';
import type { ReactNode } from 'react';

import ProjectCard, { machinesOf } from '@/components/projects/ProjectCard';
import MachineName, { machineName, THIS_MACHINE } from '@/components/servers/MachineName';
import EntityName from '@/components/ui/EntityName';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import StatusCounts from '@/components/ui/StatusCounts';
import { usePending } from '@/lib/pending';
import { workloadStatusOptions } from '@/lib/workload';
import type { ProjectRow } from '@/types/inventories';

const plural = (count: number, one: string) => `${count} ${one}${count === 1 ? '' : 's'}`;
/** One that needs nothing first in the filter, as on the cards; the rest worst first. */
const statusOptions = [...workloadStatusOptions].sort(
    (a, b) => Number(b.value === 'running') - Number(a.value === 'running'),
);

const columns: Column<ProjectRow>[] = [
    {
        id: 'name',
        label: 'Project',
        value: ({ name }) => name,
        cell: (project) => <EntityName name={project.name} look={project} fallback="projects" />,
        visibility: 'required',
        // People look for the thing they deployed, not for the project they once put it in.
        searchable: ({ name, services }) => [name, ...services.map((service) => service.name)].join('\n'),
        sortable: true,
    },
    {
        id: 'summary',
        label: 'Summary',
        value: ({ summary }) => summary,
        searchable: true,
        visibility: 'optIn',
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
        cell: ({ services }) =>
            services.length > 0 ? (
                <StatusCounts services={services} />
            ) : (
                <span className="text-fg-muted">No services</span>
            ),
        filter: { kind: 'multi', options: statusOptions },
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
        value: (project) => machinesOf(project).map(machineName),
        cell: (project) => (
            <span className="flex flex-wrap gap-x-3 gap-y-1">
                {machinesOf(project).map((server) => (
                    <MachineName key={server?.uuid ?? ''} server={server} />
                ))}
            </span>
        ),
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

const groupingsFor = (
    projects: ProjectRow[],
    machineOf = (key: string) =>
        projects.flatMap(machinesOf).find((server) => `on:${server?.uuid ?? ''}` === key) ?? null,
): ListGrouping<ProjectRow>[] => [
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
            const machines = machinesOf(project);
            return machines.length > 1 ? SEVERAL : machines.length === 1 ? `on:${machines[0]?.uuid ?? ''}` : '';
        },
        groups: [{ key: 'on:', label: THIS_MACHINE }],
        title: ({ key, label }) =>
            key.startsWith('on:') ? <MachineName server={machineOf(key)} linked={false} /> : label,
        format: (key) =>
            key === SEVERAL ? 'Several machines' : key === '' ? 'No services' : machineName(machineOf(key)),
    },
];

/** Every project, as cards or a table. */
export default function ProjectList({
    projects,
    onEdit,
    onBackups,
    empty,
}: {
    projects: ProjectRow[];
    onEdit: (project: ProjectRow) => void;
    onBackups: (project: ProjectRow) => void;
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
                <ProjectCard project={project} actions={actions} pending={pending[project.uuid] ?? null} />
            )}
            source={{ kind: 'client', rows: projects }}
            href={({ uuid }) => `/projects/${uuid}`}
            pending={({ uuid }) => pending[uuid] ?? null}
            actions={(project) => ({
                menu: [
                    { label: 'Edit details', icon: 'rename', onSelect: () => onEdit(project) },
                    { label: 'Backup settings', icon: 'backups', onSelect: () => onBackups(project) },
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
