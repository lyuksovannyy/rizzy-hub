import { Form } from '@inertiajs/react';
import { useState } from 'react';

import ContainerName from '@/components/containers/ContainerName';
import {
    answerOf,
    askAgain,
    failures,
    isFailed,
    machineName,
    machineOptions,
    notRead,
    serverGroups,
    useFleet,
    Waiting,
} from '@/components/containers/fleet';
import type { Placed } from '@/components/containers/fleet';
import OwnerName, { ownerLabel } from '@/components/containers/OwnerName';
import Field from '@/components/Field';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import Dialog, { DialogFor } from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import AppLayout from '@/layouts/AppLayout';
import { humanSize } from '@/lib/history';
import { volumePath } from '@/lib/volumeFiles';
import type { Machine, Volume } from '@/types/containers';

type Row = Placed<Volume>;

const uses = { used: 'In use', unused: 'Not used' };
const useOf = (row: Row): keyof typeof uses => (row.used_by.length > 0 ? 'used' : 'unused');

const LEFT = '/left';
/** The group of a volume: its machine, or what is left over on it. */
const placeOf = (row: Row) => (row.anonymous && useOf(row) === 'unused' ? `${row.machine.id}${LEFT}` : row.machine.id);

function columnsFor(machines: Machine[]): Column<Row>[] {
    return [
        {
            id: 'name',
            label: 'Volume',
            value: (row) => row.name,
            cell: (row) =>
                row.anonymous ? (
                    <span title={row.name}>
                        {row.name.slice(0, 12)}…{' '}
                        <span className="font-sans text-xs font-normal text-fg-muted">unnamed</span>
                    </span>
                ) : (
                    <Breakable>{row.name}</Breakable>
                ),
            visibility: 'required',
            mono: true,
            searchable: true,
            sortable: true,
        },
        {
            id: 'owner',
            label: 'Belongs to',
            value: (row) => (row.owner ? ownerLabel(row.owner) : null),
            cell: (row) => (row.owner ? <OwnerName owner={row.owner} /> : <span className="text-fg-subtle">–</span>),
            filter: { kind: 'multi' },
            searchable: true,
            sortable: true,
        },
        {
            id: 'use',
            label: 'Used by',
            value: useOf,
            cell: (row) =>
                row.used_by.length > 0 ? (
                    <span className="inline-flex flex-wrap items-start gap-x-3 gap-y-1.5">
                        {row.used_by.map(({ container, display }) => (
                            <ContainerName key={container} name={container} display={display} />
                        ))}
                    </span>
                ) : (
                    <span className="text-fg-muted">{uses.unused}</span>
                ),
            filter: { kind: 'select', options: Object.entries(uses).map(([value, label]) => ({ value, label })) },
            searchable: (row) => row.used_by.map((user) => `${user.display.name ?? ''} ${user.container}`).join(' '),
            sortable: true,
            mobile: 'secondary',
        },
        {
            id: 'size',
            label: 'Size',
            value: (row) => row.size,
            cell: (row) =>
                row.size === null ? (
                    <span className="text-fg-muted">Unknown</span>
                ) : (
                    <span className="tabular-nums">{humanSize(row.size)}</span>
                ),
            sortable: true,
            align: 'end',
            nowrap: true,
            mobile: 'secondary',
        },
        {
            id: 'created',
            label: 'Created',
            value: (row) => row.created,
            filter: { kind: 'date' },
            sortable: true,
            nowrap: true,
        },
        {
            id: 'server',
            label: 'Server',
            value: (row) => row.machine.id,
            cell: (row) => machineName(row.machine),
            filter: { kind: 'multi', options: machineOptions(machines) },
            searchable: (row) => row.machine.name,
            sortable: true,
            sortValue: (row) => row.machine.name,
        },
    ];
}

export default function VolumesIndex() {
    const fleet = useFleet<Volume>();
    const { machines, rows, waiting, failed } = fleet;
    const [deleting, setDeleting] = useState<Row | null>(null);

    const groupings: ListGrouping<Row>[] = [
        {
            id: 'server',
            label: 'Server',
            key: placeOf,
            // What nobody named and nothing uses is noise beside the data of the services.
            groups: serverGroups(machines, failed).flatMap((group) => [
                group,
                { key: `${group.key}${LEFT}`, label: `${group.label}, unnamed and not used`, collapsed: true },
            ]),
            title: ({ key }) =>
                machines
                    .filter((machine) => key === machine.id || key === `${machine.id}${LEFT}`)
                    .map((machine) => (
                        <span key={machine.id} className="inline-flex flex-wrap gap-x-1.5">
                            {machineName(machine)}
                            {key !== machine.id && <span className="text-fg-muted">unnamed, not used</span>}
                        </span>
                    ))[0],
            detail: (group) => {
                if (isFailed(group.key, failed)) return notRead;
                const sizes = rows.filter((row) => placeOf(row) === group.key).map((row) => row.size ?? 0);
                return <span className="tabular-nums">{humanSize(sizes.reduce((sum, size) => sum + size, 0))}</span>;
            },
        },
        {
            id: 'use',
            label: 'Use',
            key: useOf,
            groups: [
                { key: 'unused', label: uses.unused },
                { key: 'used', label: uses.used },
            ],
        },
    ];

    return (
        <AppLayout title="Volumes">
            <PageHeader
                icon="volumes"
                title="Volumes"
                description="Where containers keep their data. Their files open whether or not a container runs."
            />
            <SectionNav section="containers" label="Containers" />
            <Waiting machines={waiting} />
            <DataList
                id="volumes"
                label="Volumes"
                noun={['volume', 'volumes']}
                rowId={(row) => `${row.machine.id}/${row.name}`}
                columns={columnsFor(machines)}
                groupings={groupings}
                initial={{ group: 'server', sort: [{ id: 'name', desc: false }] }}
                source={{ kind: 'client', rows }}
                href={(row) => (row.owner?.kind === 'hub' ? null : `${volumePath(row.machine, row.name)}/files`)}
                actions={(row) => ({
                    primary: {
                        label: 'Browse files',
                        icon: 'folder',
                        href: `${volumePath(row.machine, row.name)}/files`,
                        reason: row.owner?.kind === 'hub' ? row.kept : null,
                    },
                    menu: [
                        {
                            label: 'Open a terminal',
                            icon: 'terminal',
                            href: `${volumePath(row.machine, row.name)}/terminal`,
                            reason: row.owner?.kind === 'hub' ? row.kept : null,
                        },
                        {
                            label: 'Delete',
                            icon: 'delete',
                            danger: true,
                            reason: row.kept,
                            onSelect: () => setDeleting(row),
                        },
                    ],
                })}
                loading={waiting.length > 0}
                error={failures(fleet, 'volumes', () => askAgain(failed.map(({ machine }) => machine)))}
                empty={
                    <EmptyState icon="volumes" title="No volumes yet">
                        A service whose Compose file names volumes creates them on its first deploy.
                    </EmptyState>
                }
            />
            <DialogFor value={deleting}>
                {(volume) => <DeleteDialog volume={volume} onClose={() => setDeleting(null)} />}
            </DialogFor>
        </AppLayout>
    );
}

function DeleteDialog({ volume, onClose }: { volume: Row; onClose: () => void }) {
    return (
        <Dialog
            open
            onClose={onClose}
            title="Delete volume"
            description={
                <>
                    {volume.size === null ? 'Everything' : humanSize(volume.size)} in it on {volume.machine.name} is
                    lost for good. The hub can bring it back only from a backup.
                </>
            }
        >
            <Form
                method="delete"
                action={volumePath(volume.machine, volume.name)}
                options={{ only: [answerOf(volume.machine)], preserveScroll: true, preserveState: true }}
                onSuccess={onClose}
                className="space-y-4"
            >
                {({ errors, processing }) => (
                    <>
                        <p className="rounded-lg bg-surface-2 px-3 py-2 font-mono text-xs/5 wrap-anywhere select-all">
                            {volume.name}
                        </p>
                        <Field
                            label="Type its name to confirm"
                            name="name"
                            required
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            className="input font-mono"
                            error={errors.name}
                        />
                        <div className="flex justify-end gap-2">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button variant="danger" disabled={processing}>
                                {processing ? 'Deleting…' : 'Delete volume'}
                            </Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}
