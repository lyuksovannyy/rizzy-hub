import { router, usePage } from '@inertiajs/react';
import { useMemo, useState } from 'react';
import type { ReactNode } from 'react';

import ServiceCard from '@/components/projects/ServiceCard';
import { StandingCell } from '@/components/services/BackupStanding';
import LiveStatus from '@/components/services/LiveStatus';
import ServiceDetailsDialog from '@/components/services/ServiceDetailsDialog';
import { BLANK, stopQuestion } from '@/components/services/shared';
import MachineName, { machineName, THIS_MACHINE } from '@/components/servers/MachineName';
import Breakable from '@/components/ui/Breakable';
import EntityName from '@/components/ui/EntityName';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import Status, { statusLabel } from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { scheduleLabels, scheduleOptions, standingOptions, standings } from '@/lib/backups';
import { confirmDraft } from '@/lib/deployDraft';
import { engineLabel, engineOptions } from '@/lib/engines';
import type { EngineChoice } from '@/lib/engines';
import { useLast } from '@/lib/last';
import { usePending } from '@/lib/pending';
import { byUrgency, isOff, isWorking, workloadStatusOptions } from '@/lib/workload';
import type { SharedProps } from '@/types';
import type { ServiceRow } from '@/types/inventories';

const deployStates = ['failed', 'cancelled', 'waiting', 'queued', 'running', 'succeeded'];

/** Something is being done to it, so the page keeps asking how it goes. */
export const isBusy = ({ status, last_deploy }: ServiceRow) =>
    isWorking(status) || ['waiting', 'queued', 'running'].includes(last_deploy?.status ?? '');

const columnsFor = (known: EngineChoice[]): Column<ServiceRow>[] => [
    {
        id: 'name',
        label: 'Service',
        value: ({ name }) => name,
        cell: (service) => <EntityName name={service.name} look={service} fallback="services" />,
        visibility: 'required',
        searchable: true,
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
        id: 'status',
        label: 'Status',
        value: ({ status }) => status,
        cell: ({ status, seen }) => <LiveStatus status={status} seen={seen} />,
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
        visibility: 'optIn',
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
                engines.map((engine) => engineLabel(known, engine)).join(', ')
            ) : (
                <span className="text-fg-muted">None</span>
            ),
        filter: { kind: 'multi', options: engineOptions(known) },
        visibility: 'optIn',
    },
    {
        id: 'backups',
        label: 'Backups',
        value: ({ backup }) => backup?.standing ?? 'off',
        cell: ({ backup }) => (backup ? <StandingCell report={backup} /> : <Status value="off" />),
        filter: { kind: 'multi', options: standingOptions },
        sortable: true,
        sortValue: ({ backup }) => standings.indexOf(backup?.standing ?? 'off'),
    },
    {
        id: 'schedule',
        label: 'Backup schedule',
        value: ({ backup_schedule }) => backup_schedule,
        cell: ({ backup_schedule }) => scheduleLabels[backup_schedule],
        filter: { kind: 'multi', options: scheduleOptions },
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

/** Whether the machines gather services. One is no category, and a header over nearly every card empties the grid. */
export const isGathered = (services: number, machines: number) => machines > 1 && services >= machines * 2;

/** The services of one project. */
export default function ServiceList({
    services,
    engines,
    empty,
}: {
    services: ServiceRow[];
    engines: EngineChoice[];
    empty: ReactNode;
}) {
    const columns = useMemo(() => columnsFor(engines), [engines]);
    const account = usePage<SharedProps>().props.auth?.id ?? 0;
    const [asked, during] = usePending();
    const [editing, setEditing] = useState<ServiceRow | null>(null);
    const edited = useLast(editing);
    const machines = new Map(services.map(({ server }) => [server?.uuid ?? '', server]));
    const run = ({ uuid }: ServiceRow, action: 'deployments' | 'stops') =>
        router.post(`/services/${uuid}/${action}`, {}, during(uuid, action === 'stops' ? 'stopping' : 'deploying'));

    const deploy = async (service: ServiceRow) => {
        if (await confirmDraft(account, service.uuid)) run(service, 'deployments');
    };

    return (
        <>
            <DataList
                id="project-services"
                label="Services"
                noun={['service', 'services']}
                rowId={({ uuid }) => uuid}
                columns={columns}
                groupings={[
                    {
                        ...groupings[0],
                        format: (key) => machineName(machines.get(key) ?? null),
                        title: ({ key }) => <MachineName server={machines.get(key) ?? null} linked={false} />,
                    },
                    ...groupings.slice(1),
                ]}
                initial={{
                    group: isGathered(services.length, machines.size) ? 'server' : null,
                    sort: [{ id: 'name', desc: false }],
                }}
                views={['cards', 'table']}
                renderCard={(service, actions, group) => (
                    <ServiceCard
                        service={service}
                        actions={actions}
                        pending={asked[service.uuid] ?? null}
                        showMachine={group !== 'server'}
                    />
                )}
                source={{ kind: 'client', rows: services }}
                href={({ uuid }) => `/services/${uuid}`}
                pending={({ uuid }) => asked[uuid] ?? null}
                actions={(service) => {
                    const busy = isBusy(service) ? 'Something is already running on it.' : null;
                    return {
                        primary: {
                            label: service.last_deploy ? 'Redeploy' : 'Deploy',
                            icon: 'deploy',
                            reason: busy ?? (service.blank ? BLANK : null),
                            onSelect: () => void deploy(service),
                        },
                        menu: [
                            {
                                label: 'Stop',
                                icon: 'stop',
                                confirm: stopQuestion(service.name),
                                reason: busy ?? (isOff(service.status) ? 'It is not running.' : null),
                                onSelect: () => run(service, 'stops'),
                            },
                            { label: 'Edit details', icon: 'rename', onSelect: () => setEditing(service) },
                            { label: 'Domains', icon: 'domains', href: `/services/${service.uuid}?tab=domains` },
                            { label: 'Deployments', icon: 'clock', href: `/services/${service.uuid}?tab=deployments` },
                            { label: 'Backups', icon: 'backups', href: `/services/${service.uuid}?tab=backups` },
                        ],
                    };
                }}
                empty={empty}
            />
            {edited && (
                <ServiceDetailsDialog
                    service={{ ...edited, icon: edited.own_icon }}
                    fallback={edited.app_icon ?? 'services'}
                    open={editing !== null}
                    onClose={() => setEditing(null)}
                />
            )}
        </>
    );
}
