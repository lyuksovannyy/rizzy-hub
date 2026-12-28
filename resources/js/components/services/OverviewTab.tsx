import { router, usePoll } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import ContainerCard, { isUp, titleOf } from '@/components/services/ContainerCard';
import type { ContainerRow } from '@/components/services/ContainerCard';
import DatabasesBlock from '@/components/services/DatabasesBlock';
import type { BackupState, DetectedDatabase } from '@/components/services/DatabasesBlock';
import LastDeployment from '@/components/services/LastDeployment';
import type { StackInfo } from '@/components/services/shared';
import VolumeCard from '@/components/services/VolumeCard';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import SectionHeader from '@/components/ui/SectionHeader';
import { calledName, portNumbers, shortImage } from '@/lib/containers';
import { updateAction } from '@/lib/imageUpdates';
import { usePending } from '@/lib/pending';
import { volumesOf } from '@/lib/serviceVolumes';
import type { ServiceVolume } from '@/lib/serviceVolumes';
import { volumePath } from '@/lib/volumeFiles';
import { byContainerUrgency, containerStatusOptions } from '@/lib/workload';
import type { ProjectService, ServiceContainer } from '@/types';
import type { BackupPlan } from '@/types/backups';
import type { LatestDeployment } from '@/types/history';
import type { ImageStandings } from '@/types/maintenance';

/** What the machine answered about a service's containers. */
export interface ContainersAnswer {
    list: ServiceContainer[];
    error: string | null;
}

const containerColumns: Column<ContainerRow>[] = [
    {
        id: 'name',
        label: 'Container',
        value: titleOf,
        name: (row) => calledName(row.name, row.display),
        visibility: 'required',
        searchable: (row) => `${row.display.name ?? ''} ${row.name}`,
        sortable: true,
    },
    {
        id: 'state',
        label: 'Status',
        value: (row) => row.status,
        filter: { kind: 'multi', options: containerStatusOptions },
        sortable: true,
        sortValue: byContainerUrgency,
    },
    {
        id: 'image',
        label: 'Image',
        value: (row) => shortImage(row.image),
        filter: { kind: 'text' },
        searchable: (row) => row.image,
        sortable: true,
    },
    {
        id: 'ports',
        label: 'Ports',
        value: (row) => portNumbers(row.ports).join(', '),
        filter: { kind: 'text' },
        searchable: true,
    },
];

const kindLabels: Record<ServiceVolume['kind'], string> = {
    unnamed: 'Unnamed',
    named: 'Named',
    external: 'Shared with other services',
    bind: 'Host path',
};
/** The service's own data first; what a redeploy deletes must not be the last thing seen. */
const kinds: ServiceVolume['kind'][] = ['named', 'unnamed', 'external', 'bind'];
const usersOf = ({ users }: ServiceVolume) => users.map(({ service, display }) => display.name || service);

export const volumeColumns: Column<ServiceVolume>[] = [
    {
        id: 'source',
        label: 'Volume',
        value: (row) => row.name,
        visibility: 'required',
        searchable: (row) => row.source,
        sortable: true,
    },
    {
        id: 'service',
        label: 'Used by',
        value: usersOf,
        filter: { kind: 'multi' },
        searchable: true,
    },
    {
        id: 'mount',
        label: 'Mounted at',
        value: (row) => row.users.map(({ target }) => target),
        searchable: true,
    },
    {
        id: 'kind',
        label: 'Kind',
        value: (row) => row.kind,
        filter: { kind: 'multi', options: kinds.map((value) => ({ value, label: kindLabels[value] })) },
        sortable: true,
        sortValue: (row) => kinds.indexOf(row.kind),
    },
];

export const volumeGroupings: ListGrouping<ServiceVolume>[] = [
    {
        id: 'kind',
        label: 'Kind',
        key: (row) => row.kind,
        groups: kinds.map((key) => ({ key, label: kindLabels[key] })),
    },
];

/** Every card says its kind; headers would only spread a handful of them over the page. */
export const volumeOrder = {
    sort: [
        { id: 'kind', desc: false },
        { id: 'source', desc: false },
    ],
};

/** Until the machine answers, the containers the saved file promises keep their places. */
function promised({ displays }: StackInfo, service: ProjectService): ContainerRow[] {
    if (service.status === 'new') return [];
    return Object.entries(displays).map(([name, display]) => ({
        name: `${service.app_name}-${name}`,
        service: name,
        display,
        image: '',
        status: '',
        status_detail: null,
        reason: null,
        has_check: false,
        started: null,
        ports: [],
        volumes: [],
        waiting: true,
    }));
}

export default function OverviewTab({
    service,
    machine,
    target,
    containers,
    latest,
    undeployed,
    stack,
    updates,
    detected,
    backups,
    latestBackup,
    hasStorage,
    unanswered,
    deploying,
    busy,
    onDeployments,
    onCompose,
}: {
    service: ProjectService;
    /** The name of what it runs on. */
    machine: string;
    target: string;
    /** Undefined until its machine has answered for the first time. */
    containers?: ContainersAnswer;
    latest: LatestDeployment | null;
    /** The Compose services only the saved file has. */
    undeployed: string[];
    stack: StackInfo;
    /** Of the containers that ask for newer images, how these stand. */
    updates: ImageStandings;
    detected: DetectedDatabase[];
    backups: BackupState;
    latestBackup: BackupPlan['latest'];
    hasStorage: boolean;
    /** The hub did not answer when it was last asked for the containers. */
    unanswered: boolean;
    /** A deploy is running or waits for its turn, on a machine that answers. */
    deploying: boolean;
    /** Something is going on with the service, so nothing else can start. */
    busy: boolean;
    onDeployments: () => void;
    onCompose: () => void;
}) {
    // A deploy stops and replaces containers while the page is open.
    const { start, stop } = usePoll(
        5000,
        { only: ['containers'], onHttpException: ({ status }) => (status >= 500 ? false : undefined) },
        { autoStart: false, mode: 'rest' },
    );
    useEffect(() => {
        if (deploying) start();
        else stop();
    }, [deploying, start, stop]);

    const pageOf = (container: string, page: 'logs' | 'terminal') =>
        `/containers/${target}/${encodeURIComponent(container)}/${page}`;
    // Before the first deploy there is no volume, and a path on the machine isn't one.
    const filesOf = ({ kind, source }: ServiceVolume) =>
        kind === 'bind' || service.status === 'new' ? null : `${volumePath({ id: target }, source)}/files`;
    const [pending, during] = usePending();
    const restart = ({ name }: ContainerRow) =>
        router.post(
            `/containers/${target}/${encodeURIComponent(name)}/actions`,
            { action: 'restart' },
            { ...during(name, 'restarting'), only: ['containers', 'flash'] },
        );
    const volumes = volumesOf(service.app_name, stack.volumes, stack.displays, containers?.list ?? []);
    const unread = unanswered ? 'The hub did not answer.' : containers?.error;

    return (
        <>
            {latest && <LastDeployment latest={latest} onOpen={onDeployments} />}

            <section className="space-y-3">
                <SectionHeader
                    title="Containers"
                    actions={
                        Object.keys(updates).length > 0 && (
                            <CheckImages service={service.uuid} busy={busy || service.status === 'new'} />
                        )
                    }
                />
                <DataList
                    id="service-containers"
                    label="Containers"
                    noun={['container', 'containers']}
                    rowId={(container) => container.name}
                    columns={containerColumns}
                    initial={{
                        sort: [
                            { id: 'state', desc: false },
                            { id: 'name', desc: false },
                        ],
                    }}
                    source={{ kind: 'client', rows: containers?.list ?? (unanswered ? [] : promised(stack, service)) }}
                    loading={!containers && !unanswered}
                    views={['cards']}
                    href={(container) => pageOf(container.name, 'logs')}
                    pending={(container) => pending[container.name] ?? null}
                    actions={(container) => ({
                        menu: [
                            updateAction({
                                service: service.uuid,
                                name: container.service ?? '',
                                title: titleOf(container),
                                standing: updates[container.service ?? ''],
                                busy,
                            }),
                            {
                                label: 'Restart',
                                icon: 'restart',
                                confirm: `Restart ${titleOf(container)}? It doesn't answer until it is up again.`,
                                reason: busy
                                    ? 'Something is already running on it.'
                                    : isUp(container)
                                      ? null
                                      : 'It is not running. Deploy to start it.',
                                onSelect: () => restart(container),
                            },
                            {
                                label: 'Shell',
                                icon: 'code',
                                href: pageOf(container.name, 'terminal'),
                                reason: isUp(container) ? null : 'It has to run first.',
                            },
                        ],
                    })}
                    renderCard={(container, actions) => (
                        <ContainerCard
                            container={container}
                            standing={updates[container.service ?? '']}
                            pending={pending[container.name] ?? null}
                            href={pageOf(container.name, 'logs')}
                            actions={actions}
                        />
                    )}
                    error={unread && <Unread machine={machine} error={unread} />}
                    empty={
                        <EmptyState icon="containers" title="No containers yet">
                            {deploying
                                ? 'A deployment is running. They appear here when it succeeds.'
                                : 'Deploy to create and start them.'}
                        </EmptyState>
                    }
                />
            </section>

            <DatabasesBlock
                service={service}
                detected={detected}
                undeployed={undeployed}
                backups={backups}
                latest={latestBackup}
                hasStorage={hasStorage}
            />

            <section className="space-y-3">
                <SectionHeader title="Volumes" />
                <DataList
                    id="service-volumes"
                    label="Volumes"
                    noun={['volume', 'volumes']}
                    rowId={(volume) => volume.source}
                    columns={volumeColumns}
                    groupings={volumeGroupings}
                    initial={volumeOrder}
                    source={{ kind: 'client', rows: volumes }}
                    views={['cards']}
                    href={filesOf}
                    actions={(volume) => ({
                        menu: [
                            filesOf(volume) !== null && {
                                label: 'Open a terminal',
                                icon: 'terminal',
                                href: `${volumePath({ id: target }, volume.source)}/terminal`,
                            },
                        ],
                    })}
                    renderCard={(volume, actions) => (
                        <VolumeCard
                            volume={volume}
                            backups={backups}
                            fileRead={stack.error === null}
                            href={filesOf(volume)}
                            logs={(container) => pageOf(container, 'logs')}
                            actions={actions}
                        />
                    )}
                    error={stack.error && <Unparsed error={stack.error} onCompose={onCompose} />}
                    empty={
                        <p className="text-sm text-fg-muted">
                            {/* A container can hold a volume the file doesn't name. */}
                            {containers && !unread
                                ? 'This service keeps no data.'
                                : 'The Compose file declares no volumes.'}
                        </p>
                    }
                />
            </section>
        </>
    );
}

/** Asks the registries about the images that want to be updated. It installs nothing. */
function CheckImages({ service, busy }: { service: string; busy: boolean }) {
    const [asking, setAsking] = useState(false);

    return (
        <Button
            type="button"
            variant="ghost"
            size="sm"
            icon="update"
            disabled={asking || busy}
            onClick={() =>
                router.post(
                    `/services/${service}/image-checks`,
                    {},
                    {
                        preserveScroll: true,
                        preserveState: true,
                        async: true,
                        onStart: () => setAsking(true),
                        onFinish: () => setAsking(false),
                    },
                )
            }
        >
            {asking ? 'Checking…' : 'Check for updates'}
        </Button>
    );
}

/** Why the volumes and databases can't be told from the saved file, and where to mend it. */
function Unparsed({ error, onCompose }: { error: string; onCompose: () => void }) {
    return (
        <div className="flex flex-wrap items-start gap-3">
            <p className="min-w-0 flex-1 basis-60">
                <span className="font-medium">
                    Could not read the Compose file, so its volumes and databases may be missing here.
                </span>{' '}
                <span className="text-fg-muted">{error}</span>
            </p>
            <Button type="button" variant="ghost" size="sm" className="-my-1 shrink-0" onClick={onCompose}>
                Open Compose
            </Button>
        </div>
    );
}

/** Why the machine could not be read, with a way to ask it again. */
function Unread({ machine, error }: { machine: string; error: string }) {
    const [asking, setAsking] = useState(false);

    return (
        <div className="flex flex-wrap items-start gap-3">
            <p className="min-w-0 flex-1 basis-60">
                <span className="font-medium">Could not read the containers on {machine}.</span>{' '}
                <span className="text-fg-muted">{error}</span>
            </p>
            <Button
                type="button"
                variant="ghost"
                size="sm"
                className="-my-1 shrink-0"
                disabled={asking}
                onClick={() =>
                    router.reload({
                        only: ['containers'],
                        onStart: () => setAsking(true),
                        onFinish: () => setAsking(false),
                    })
                }
            >
                {asking ? 'Asking…' : 'Ask again'}
            </Button>
        </div>
    );
}
