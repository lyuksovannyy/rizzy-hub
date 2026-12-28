import { Link, router } from '@inertiajs/react';
import { useState } from 'react';

import ContainerName from '@/components/containers/ContainerName';
import CleanupDialog, { imageCount } from '@/components/containers/CleanupDialog';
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
import OwnerName from '@/components/containers/OwnerName';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import { DialogFor } from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import AppLayout from '@/layouts/AppLayout';
import { calledName } from '@/lib/containers';
import { humanSize } from '@/lib/history';
import type { Image, Machine } from '@/types/containers';

type Row = Placed<Image>;

const uses = { used: 'In use', unused: 'Not used', untagged: 'Untagged, not used' };
const useOf = (row: Row): keyof typeof uses =>
    row.used_by.length > 0 ? 'used' : row.tags.length === 0 ? 'untagged' : 'unused';

const nameOf = (row: Row) => row.tags[0] ?? row.repositories[0] ?? row.id.slice(0, 12);

function columnsFor(machines: Machine[]): Column<Row>[] {
    return [
        {
            id: 'name',
            label: 'Image',
            value: nameOf,
            cell: (row) => (
                <>
                    <Breakable>{nameOf(row)}</Breakable>
                    {row.tags.length > 1 && (
                        <span
                            title={row.tags.slice(1).join('\n')}
                            className="font-sans text-xs font-normal text-fg-muted"
                        >
                            {' '}
                            and {row.tags.length - 1} more {row.tags.length === 2 ? 'name' : 'names'}
                        </span>
                    )}
                </>
            ),
            visibility: 'required',
            mono: true,
            searchable: (row) => [...row.tags, ...row.repositories, row.id].join(' '),
            sortable: true,
        },
        {
            id: 'use',
            label: 'Used by',
            value: useOf,
            cell: (row) => <Users row={row} />,
            filter: {
                kind: 'multi',
                options: Object.entries(uses).map(([value, label]) => ({ value, label })),
            },
            searchable: (row) =>
                row.used_by
                    .map((user) => `${user.display.name ?? ''} ${user.container} ${user.owner?.name ?? ''}`)
                    .join(' '),
            sortable: true,
            mobile: 'secondary',
        },
        {
            id: 'size',
            label: 'Size',
            value: (row) => row.size,
            cell: (row) => <span className="tabular-nums">{humanSize(row.size)}</span>,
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
        {
            id: 'id',
            label: 'ID',
            value: (row) => row.id.slice(0, 12),
            mono: true,
            visibility: 'optIn',
        },
    ];
}

/** The services an image is for, and the containers nobody claims. */
function Users({ row }: { row: Row }) {
    const kind = useOf(row);
    if (kind !== 'used') return <span className="text-fg-muted">{uses[kind]}</span>;

    const users = [...new Map(row.used_by.map((user) => [user.owner?.key ?? user.container, user])).values()];

    return (
        <span
            title={row.used_by.map((user) => calledName(user.container, user.display)).join('\n')}
            className="inline-flex flex-wrap items-start gap-x-3 gap-y-1.5 pointer-coarse:gap-y-0"
        >
            {/* Lines of their own on touch: what follows is no link and needs none of their height. */}
            <span className="tap-lines contents flex-wrap items-start gap-x-3 pointer-coarse:inline-flex">
                {users
                    .slice(0, 3)
                    .map(({ container, display, owner }) =>
                        owner ? (
                            <OwnerName key={owner.key} owner={owner} />
                        ) : (
                            <ContainerName key={container} name={container} display={display} />
                        ),
                    )}
            </span>
            {users.length > 3 && <span className="text-fg-muted">and {users.length - 3} more</span>}
        </span>
    );
}

export default function ImagesIndex() {
    const fleet = useFleet<Image>();
    const { machines, rows, waiting, failed } = fleet;
    const [cleaning, setCleaning] = useState<Machine | null>(null);
    const [deleting, setDeleting] = useState<ReadonlySet<string>>(new Set());
    const key = (row: Row) => `${row.machine.id}/${row.id}`;
    const deletable = (machine: Machine) => rows.filter((row) => row.machine.id === machine.id && row.kept === null);
    const cleanable = machines.filter((machine) => deletable(machine).length > 0);

    const remove = (row: Row) =>
        router.post(
            `/images/${row.machine.id}/cleanups`,
            { images: [row.id] },
            {
                only: [answerOf(row.machine)],
                preserveScroll: true,
                preserveState: true,
                async: true,
                onStart: () => setDeleting((current) => new Set(current).add(key(row))),
                onFinish: () => setDeleting((current) => new Set([...current].filter((other) => other !== key(row)))),
            },
        );

    const groupings: ListGrouping<Row>[] = [
        {
            id: 'server',
            label: 'Server',
            key: (row) => row.machine.id,
            groups: serverGroups(machines, failed),
            title: ({ key }) => machines.filter((machine) => machine.id === key).map(machineName)[0],
            detail: (group) => {
                if (isFailed(group.key, failed)) return notRead;
                const machine = machines.find(({ id }) => id === group.key);
                const unused = machine ? deletable(machine) : [];
                return unused.length === 0 ? (
                    'Nothing to clean up'
                ) : (
                    <span className="tabular-nums">
                        {imageCount(unused.length)} not used,{' '}
                        {humanSize(unused.reduce((sum, image) => sum + image.size, 0))}
                    </span>
                );
            },
        },
        {
            id: 'use',
            label: 'Use',
            key: useOf,
            groups: Object.entries(uses)
                .reverse()
                .map(([value, label]) => ({ key: value, label })),
        },
    ];

    return (
        <AppLayout title="Images">
            <PageHeader
                icon="images"
                title="Images"
                description={
                    <>
                        What containers are made from. How many old ones stay is set in{' '}
                        <Link href="/settings/maintenance" className="text-accent-ink hover:underline">
                            Maintenance
                        </Link>
                        .
                    </>
                }
                actions={
                    <Button
                        type="button"
                        variant="ghost"
                        icon="delete"
                        disabled={cleanable.length === 0}
                        onClick={() => setCleaning(cleanable[0])}
                    >
                        Clean up images
                    </Button>
                }
            />
            <SectionNav section="containers" label="Containers" />
            <Waiting machines={waiting} />
            <DataList
                id="images"
                label="Images"
                noun={['image', 'images']}
                rowId={key}
                columns={columnsFor(machines)}
                groupings={groupings}
                initial={{ group: 'server', sort: [{ id: 'size', desc: true }] }}
                source={{ kind: 'client', rows }}
                pending={(row) => (deleting.has(key(row)) ? 'deleting' : null)}
                actions={(row) => ({
                    menu: [
                        {
                            label: 'Delete',
                            icon: 'delete',
                            danger: true,
                            confirm:
                                row.tags.length === 0
                                    ? `Delete the untagged image ${row.id.slice(0, 12)} on ${row.machine.name}?`
                                    : `Delete ${nameOf(row)} on ${row.machine.name}? It has to be pulled or built again before anything can use it.`,
                            reason: row.kept,
                            onSelect: () => remove(row),
                        },
                    ],
                })}
                loading={waiting.length > 0}
                error={failures(fleet, 'images', () => askAgain(failed.map(({ machine }) => machine)))}
                empty={
                    <EmptyState icon="images" title="No images yet">
                        The first deploy on a machine pulls or builds one.
                    </EmptyState>
                }
            />
            <DialogFor value={cleaning}>
                {(start) => (
                    <CleanupDialog machines={cleanable} images={rows} start={start} onClose={() => setCleaning(null)} />
                )}
            </DialogFor>
        </AppLayout>
    );
}
