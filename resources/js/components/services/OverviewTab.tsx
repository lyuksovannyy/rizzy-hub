import { router } from '@inertiajs/react';
import { useState } from 'react';

import type { StackInfo } from '@/components/services/shared';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import LogView from '@/components/ui/LogView';
import Status, { statusLabel } from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { isActive, operationLabel } from '@/lib/history';
import type { Container, Volume, VolumeKind } from '@/types';
import type { LatestDeployment } from '@/types/history';

/** Worst first. */
const containerStates = ['dead', 'restarting', 'exited', 'paused', 'created', 'running'];

const containerColumns: Column<Container>[] = [
    {
        id: 'name',
        label: 'Container',
        value: (row) => row.name,
        visibility: 'required',
        mono: true,
        searchable: true,
        sortable: true,
    },
    {
        id: 'state',
        label: 'Status',
        value: (row) => row.state,
        cell: (row) => (
            <span className="block">
                <Status value={row.state} />
                <span className="block text-xs text-fg-muted">{row.status}</span>
            </span>
        ),
        filter: { kind: 'multi', options: containerStates.map((value) => ({ value, label: statusLabel(value) })) },
        sortable: true,
        sortValue: (row) => containerStates.indexOf(row.state),
        mobile: 'secondary',
    },
    {
        id: 'image',
        label: 'Image',
        value: (row) => row.image,
        filter: { kind: 'text' },
        searchable: true,
        sortable: true,
        mono: true,
    },
    {
        id: 'ports',
        label: 'Ports',
        value: (row) => row.ports.join(', '),
        filter: { kind: 'text' },
        searchable: true,
        mono: true,
    },
    {
        id: 'id',
        label: 'ID',
        value: (row) => row.id.slice(0, 12),
        searchable: (row) => row.id,
        mono: true,
        visibility: 'optIn',
    },
];

/** What a volume is, and what that means for its data. */
const volumeKinds: Record<VolumeKind, { label: string; backups: string }> = {
    named: { label: 'Named', backups: 'Backed up' },
    external: { label: 'Shared with other services', backups: 'Not backed up' },
    bind: { label: 'Host path', backups: 'Not backed up' },
};
const kinds = Object.keys(volumeKinds) as VolumeKind[];

export const volumeColumns: Column<Volume>[] = [
    {
        id: 'source',
        label: 'Volume',
        value: (row) => row.source,
        visibility: 'required',
        mono: true,
        searchable: true,
        sortable: true,
    },
    {
        id: 'service',
        label: 'Used by',
        value: (row) => row.service,
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
        mono: true,
    },
    {
        id: 'mount',
        label: 'Mounted at',
        value: (row) => row.target,
        filter: { kind: 'text' },
        searchable: true,
        sortable: true,
        mono: true,
        mobile: 'secondary',
    },
    {
        id: 'kind',
        label: 'Kind',
        value: (row) => row.kind,
        filter: { kind: 'multi', options: kinds.map((value) => ({ value, label: volumeKinds[value].label })) },
        sortable: true,
        visibility: 'optIn',
    },
    {
        id: 'backups',
        label: 'Backups',
        value: (row) => row.kind === 'named',
        cell: (row) => (
            <span className={row.kind === 'named' ? 'text-fg-muted' : 'text-warning'}>
                {volumeKinds[row.kind].backups}
            </span>
        ),
        filter: { kind: 'boolean', yes: 'Backed up', no: 'Not backed up' },
        nowrap: true,
        mobile: 'secondary',
    },
];

export const volumeGroupings: ListGrouping<Volume>[] = [
    {
        id: 'kind',
        label: 'Kind',
        key: (row) => row.kind,
        groups: kinds.map((key) => ({ key, label: volumeKinds[key].label })),
    },
    { id: 'service', label: 'Used by', key: (row) => row.service },
];

export default function OverviewTab({
    machine,
    target,
    containers,
    latest,
    stack,
    onAllDeployments,
}: {
    /** The name of what it runs on. */
    machine: string;
    target: string;
    containers: { list: Container[]; error: string | null };
    latest: LatestDeployment | null;
    stack: StackInfo;
    onAllDeployments: () => void;
}) {
    const [asking, setAsking] = useState(false);

    return (
        <>
            <section className="space-y-3">
                <h2 className="text-base font-medium">Containers</h2>
                <DataList
                    id="service-containers"
                    label="Containers"
                    noun={['container', 'containers']}
                    rowId={(container) => container.id}
                    columns={containerColumns}
                    initial={{ sort: [{ id: 'name', desc: false }] }}
                    source={{ kind: 'client', rows: containers.list }}
                    actions={(container) => ({
                        primary: { label: 'Logs', href: `/containers/${target}/${container.name}/logs` },
                    })}
                    error={
                        containers.error && (
                            <div className="flex items-start gap-3">
                                <p className="min-w-0">
                                    <span className="font-medium">Could not read the containers on {machine}.</span>{' '}
                                    <span className="text-fg-muted">{containers.error}</span>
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
                        )
                    }
                    empty={
                        <EmptyState icon="containers" title="Nothing running">
                            Deploy to start the containers.
                        </EmptyState>
                    }
                />
            </section>

            {latest && (
                <section className="card space-y-3">
                    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm">
                        <h2 className="text-base font-medium">Last deployment</h2>
                        <span className="text-fg-muted">{operationLabel(latest)}</span>
                        <Status value={latest.status} kind="job" />
                        <Time value={latest.created_at} className="text-fg-muted" />
                        <button
                            type="button"
                            className="tap ml-auto text-accent-ink hover:underline"
                            onClick={onAllDeployments}
                        >
                            All deployments
                        </button>
                    </div>
                    <LogView
                        // A new deployment starts at its end again, wherever the last one was scrolled to.
                        key={latest.uuid}
                        label="The end of its log"
                        text={latest.log}
                        follow
                        empty={isActive(latest.status) ? 'Waiting for the first line' : 'This one left no log'}
                        className="max-h-64"
                    />
                </section>
            )}

            <section className="space-y-3">
                <h2 className="text-base font-medium">Volumes</h2>
                <DataList
                    id="service-volumes"
                    label="Volumes"
                    noun={['volume', 'volumes']}
                    rowId={(volume) => `${volume.service}:${volume.target}`}
                    columns={volumeColumns}
                    groupings={volumeGroupings}
                    initial={{ group: 'kind', sort: [{ id: 'source', desc: false }] }}
                    source={{ kind: 'client', rows: stack.volumes }}
                    empty={<p className="text-sm text-fg-muted">This service keeps no data.</p>}
                />
            </section>
        </>
    );
}
