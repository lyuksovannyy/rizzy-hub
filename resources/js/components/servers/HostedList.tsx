import { Link } from '@inertiajs/react';

import SeenNote from '@/components/services/SeenNote';
import Breakable from '@/components/ui/Breakable';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import Status from '@/components/ui/Status';
import { byUrgency, workloadStatusOptions } from '@/lib/workload';
import type { HostedRow } from '@/types/inventories';

const columns: Column<HostedRow>[] = [
    {
        id: 'name',
        label: 'Name',
        value: ({ name }) => name,
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'status',
        label: 'Status',
        value: ({ status }) => status,
        cell: ({ status, seen }) => (
            <>
                <Status value={status} />
                <SeenNote seen={seen} />
            </>
        ),
        filter: { kind: 'multi', options: workloadStatusOptions },
        sortable: true,
        sortValue: byUrgency,
        mobile: 'secondary',
    },
    {
        id: 'project',
        label: 'Project',
        value: ({ project }) => project?.name,
        cell: ({ project }) =>
            project && (
                <Link href={`/projects/${project.uuid}`} className="hover:underline">
                    <Breakable>{project.name}</Breakable>
                </Link>
            ),
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
        mobile: 'secondary',
    },
];

const groupings: ListGrouping<HostedRow>[] = [
    {
        id: 'kind',
        label: 'Kind',
        key: ({ kind }) => kind,
        groups: [
            { key: 'service', label: 'Services' },
            { key: 'database', label: 'Databases' },
        ],
    },
    { id: 'project', label: 'Project', key: ({ project }) => project?.name ?? '' },
];

/** What the hub deployed on one server. */
export default function HostedList({ hosted }: { hosted: HostedRow[] }) {
    return (
        <section aria-labelledby="hosted-title" className="space-y-3">
            <h2 id="hosted-title" className="text-base font-medium">
                What runs here
            </h2>
            <DataList
                id="server-hosted"
                label="Services and databases"
                noun={['item', 'items']}
                rowId={({ uuid }) => uuid}
                columns={columns}
                groupings={groupings}
                initial={{ group: 'kind', sort: [{ id: 'name', desc: false }] }}
                source={{ kind: 'client', rows: hosted }}
                href={({ kind, uuid }) => `/${kind === 'service' ? 'services' : 'databases'}/${uuid}`}
                empty={
                    <EmptyState icon="projects" title="Nothing deployed here">
                        Pick this server when you create a service in a project.
                    </EmptyState>
                }
            />
        </section>
    );
}
