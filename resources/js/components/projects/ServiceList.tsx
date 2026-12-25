import { router } from '@inertiajs/react';
import type { ReactNode } from 'react';

import SeenNote from '@/components/services/SeenNote';
import MachineName, { machineName, THIS_MACHINE } from '@/components/servers/MachineName';
import Breakable from '@/components/ui/Breakable';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import Status, { statusLabel } from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { usePending } from '@/lib/pending';
import { byUrgency, isUp, workloadStatusOptions } from '@/lib/workload';
import type { Database } from '@/types';
import type { ServiceRow } from '@/types/inventories';

export const engineLabel: Record<Database['engine'], string> = {
    postgres: 'PostgreSQL',
    mariadb: 'MariaDB',
    mysql: 'MySQL',
    mongodb: 'MongoDB',
};
export const engineOptions = Object.entries(engineLabel).map(([value, label]) => ({ value, label }));

const deployStates = ['failed', 'waiting', 'queued', 'running', 'succeeded'];

/** Something is being done to it, so the page keeps asking how it goes. */
export const isBusy = ({ status, last_deploy }: ServiceRow) =>
    ['deploying', 'restoring', 'removing'].includes(status) ||
    ['waiting', 'queued', 'running'].includes(last_deploy?.status ?? '');

const columns: Column<ServiceRow>[] = [
    {
        id: 'name',
        label: 'Service',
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
        id: 'server',
        label: 'Server',
        value: ({ server }) => machineName(server),
        cell: ({ server }) => <MachineName server={server} />,
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
        mobile: 'secondary',
    },
    {
        id: 'domains',
        label: 'Domains',
        value: ({ domains }) => domains.length,
        filter: { kind: 'number' },
        searchable: ({ domains, internal_host }) => [...domains, internal_host ?? ''].join('\n'),
        sortable: true,
        align: 'end',
    },
    {
        id: 'deployed',
        label: 'Last deploy',
        value: ({ last_deploy }) => last_deploy?.at,
        cell: ({ last_deploy }) =>
            last_deploy ? (
                <span className="inline-flex flex-wrap items-center gap-x-2">
                    <Time value={last_deploy.at} />
                    {last_deploy.status !== 'succeeded' && <Status value={last_deploy.status} kind="job" />}
                </span>
            ) : (
                <span className="text-fg-muted">Never</span>
            ),
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
    },
    {
        id: 'source',
        label: 'Source',
        value: ({ repository }) => (repository ? 'git' : 'compose'),
        cell: ({ repository }) =>
            repository ? (
                <span className="font-mono">
                    <Breakable>{repository}</Breakable>
                </span>
            ) : (
                'Compose file'
            ),
        filter: {
            kind: 'select',
            options: [
                { value: 'git', label: 'Git repository' },
                { value: 'compose', label: 'Compose file' },
            ],
        },
        searchable: ({ repository }) => repository ?? 'Compose file',
    },
    {
        id: 'result',
        label: 'Last deploy result',
        value: ({ last_deploy }) => last_deploy?.status,
        cell: ({ last_deploy }) => (last_deploy ? <Status value={last_deploy.status} kind="job" /> : 'Never deployed'),
        filter: { kind: 'multi', options: deployStates.map((value) => ({ value, label: statusLabel(value, 'job') })) },
        visibility: 'optIn',
        nowrap: true,
    },
    {
        id: 'engines',
        label: 'Databases inside',
        value: ({ engines }) => engines,
        cell: ({ engines }) =>
            engines.length > 0 ? (
                engines.map((engine) => engineLabel[engine]).join(', ')
            ) : (
                <span className="text-fg-muted">None</span>
            ),
        filter: { kind: 'multi', options: engineOptions },
        visibility: 'optIn',
    },
    {
        id: 'backups',
        label: 'Backups',
        value: ({ backup_schedule }) => backup_schedule,
        filter: {
            kind: 'multi',
            options: [
                { value: 'daily', label: 'Daily' },
                { value: 'weekly', label: 'Weekly' },
                { value: 'off', label: 'Off' },
            ],
        },
        visibility: 'optIn',
    },
    { id: 'branch', label: 'Branch', value: ({ branch }) => branch, mono: true, visibility: 'optIn' },
    {
        id: 'commit',
        label: 'Commit',
        value: ({ commit }) => commit?.slice(0, 7),
        searchable: ({ commit }) => commit ?? '',
        mono: true,
        visibility: 'optIn',
    },
    {
        id: 'internal',
        label: 'Internal name',
        value: ({ internal_host }) => internal_host,
        mono: true,
        visibility: 'optIn',
    },
    {
        id: 'app',
        label: 'Container prefix',
        value: ({ app_name }) => app_name,
        searchable: true,
        mono: true,
        visibility: 'optIn',
    },
    {
        id: 'created',
        label: 'Created',
        value: ({ created_at }) => created_at,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
        visibility: 'optIn',
    },
];

const groupings: ListGrouping<ServiceRow>[] = [
    {
        id: 'server',
        label: 'Server',
        key: ({ server }) => server?.uuid ?? '',
        groups: [{ key: '', label: THIS_MACHINE }],
    },
    {
        id: 'status',
        label: 'Status',
        key: ({ status }) => status,
        groups: workloadStatusOptions.map(({ value, label }) => ({ key: value, label })),
        format: (key) => statusLabel(key),
    },
    {
        id: 'source',
        label: 'Source',
        key: ({ repository }) => (repository ? 'git' : 'compose'),
        groups: [
            { key: 'compose', label: 'Compose file' },
            { key: 'git', label: 'Git repository' },
        ],
    },
];

/** The services of one project. */
export default function ServiceList({ services, empty }: { services: ServiceRow[]; empty: ReactNode }) {
    const [asked, during] = usePending();
    const names = new Map(services.map(({ server }) => [server?.uuid ?? '', machineName(server)]));
    const run = ({ uuid }: ServiceRow, action: 'deployments' | 'stops') =>
        router.post(`/services/${uuid}/${action}`, {}, during(uuid, action === 'stops' ? 'stopping' : 'deploying'));

    return (
        <DataList
            id="project-services"
            label="Services"
            noun={['service', 'services']}
            rowId={({ uuid }) => uuid}
            columns={columns}
            groupings={[{ ...groupings[0], format: (key) => names.get(key) ?? key }, ...groupings.slice(1)]}
            // One machine is not a category.
            initial={{ group: names.size > 1 ? 'server' : null, sort: [{ id: 'name', desc: false }] }}
            source={{ kind: 'client', rows: services }}
            href={({ uuid }) => `/services/${uuid}`}
            pending={({ uuid }) => asked[uuid] ?? null}
            actions={(service) => {
                const busy = isBusy(service) ? 'Something is already running on it.' : null;
                return {
                    primary: {
                        label: service.last_deploy ? 'Redeploy' : 'Deploy',
                        reason: busy,
                        onSelect: () => run(service, 'deployments'),
                    },
                    menu: [
                        {
                            label: 'Stop',
                            icon: 'close',
                            confirm: `Stop ${service.name}? Its containers are kept, and it answers nobody until you deploy it again.`,
                            reason: busy ?? (isUp(service.status) ? null : 'It is not running.'),
                            onSelect: () => run(service, 'stops'),
                        },
                        { label: 'Domains', icon: 'domains', href: `/services/${service.uuid}?tab=domains` },
                        { label: 'Deployments', icon: 'clock', href: `/services/${service.uuid}?tab=deployments` },
                        { label: 'Backups', icon: 'backups', href: `/services/${service.uuid}?tab=backups` },
                    ],
                };
            }}
            empty={empty}
        />
    );
}
