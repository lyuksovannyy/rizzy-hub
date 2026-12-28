import { Link, router } from '@inertiajs/react';
import { useEffect, useMemo, useState } from 'react';

import ContainerDetails from '@/components/containers/ContainerDetails';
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
import type { Fleet, Placed } from '@/components/containers/fleet';
import OwnerName, { ownerLabel } from '@/components/containers/OwnerName';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import EntityName from '@/components/ui/EntityName';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping, RowAction } from '@/components/ui/list/DataList';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import Status, { statusLabel } from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import { calledName, portNumbers, shortImage, shownName } from '@/lib/containers';
import { byContainerUrgency, containerStatusOptions } from '@/lib/workload';
import type { Container, Machine, Owner } from '@/types/containers';

type Row = Placed<Container>;
type Action = 'start' | 'stop' | 'restart' | 'remove';

/** These need a look: they lead the list, and their stack's header says so. */
const troubled = ['dead', 'failed', 'unhealthy', 'missing', 'restarting'];
const isUp = (row: Row) => ['running', 'starting', 'unhealthy', 'restarting', 'paused'].includes(row.status);

const pageOf = (row: Row, page: 'logs' | 'terminal') =>
    `/containers/${row.machine.id}/${encodeURIComponent(row.name)}/${page}`;

function columnsFor(machines: Machine[]): Column<Row>[] {
    return [
        {
            id: 'name',
            label: 'Container',
            value: (row) => row.name,
            name: (row) => calledName(row.name, row.display),
            cell: (row) => <ContainerName name={row.name} display={row.display} />,
            visibility: 'required',
            searchable: (row) => `${row.display.name ?? ''} ${row.name} ${row.owner?.name ?? ''}`,
            sortable: true,
            sortValue: (row) => shownName(row.name, row.display),
        },
        {
            id: 'state',
            label: 'State',
            value: (row) => row.status,
            cell: (row) => (
                <Status
                    value={row.status}
                    detail={row.status_detail ?? undefined}
                    hint={row.status === 'running' && !row.health ? 'It runs; it has no health check' : undefined}
                />
            ),
            filter: { kind: 'multi', options: containerStatusOptions },
            sortable: true,
            sortValue: byContainerUrgency,
            mobile: 'secondary',
            nowrap: true,
        },
        {
            id: 'image',
            label: 'Image',
            value: (row) => shortImage(row.image),
            cell: (row) => (
                <>
                    <span title={row.image}>
                        <Breakable>{shortImage(row.image)}</Breakable>
                    </span>
                    {row.update && (
                        <span className="mt-1 block font-sans text-sm">
                            <Status value="available" detail={row.update.version ?? undefined} />
                            <span className="block text-xs text-fg-muted">
                                The hub didn't start this container, so update it where it was started.
                            </span>
                        </span>
                    )}
                </>
            ),
            filter: { kind: 'text' },
            searchable: (row) => row.image,
            sortable: true,
            mono: true,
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
            mobile: 'secondary',
        },
        {
            id: 'ports',
            label: 'Ports',
            value: (row) => portNumbers(row.ports).join(', '),
            cell: (row) => (
                <span title={row.ports.join('\n')} className="font-mono text-xs/5">
                    {portNumbers(row.ports).join(', ') || <span className="text-fg-subtle">–</span>}
                </span>
            ),
            searchable: true,
        },
        {
            id: 'created',
            label: 'Created',
            value: (row) => row.created,
            filter: { kind: 'date' },
            sortable: true,
            nowrap: true,
            visibility: 'optIn',
        },
        // The default grouping says it already, but the other groupings and the open row don't.
        {
            id: 'stack',
            label: 'Stack',
            value: (row) => row.owner?.name,
            cell: (row) => (row.owner ? <OwnerName owner={row.owner} /> : <span className="text-fg-subtle">–</span>),
            filter: { kind: 'multi' },
            sortable: true,
            visibility: 'optIn',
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
}

const HUB = 'hub';
const NONE = 'none';
const NO_STACK = 'Not part of a stack';
/** Always of one machine, which the group's header names in place of a column. */
const stackKey = ({ owner, machine }: Row) =>
    `${machine.id}/${owner === null ? NONE : owner.kind === 'hub' ? HUB : owner.key}`;

function groupingsFor({ rows, machines, failed }: Fleet<Container>): ListGrouping<Row>[] {
    const stacks = new Map<string, { owner: Owner; machine: Machine }>();
    for (const row of rows) {
        if (row.owner && row.owner.kind !== 'hub')
            stacks.set(stackKey(row), { owner: row.owner, machine: row.machine });
    }
    const troubles = new Map<string, Row[]>();
    for (const row of rows.filter(({ status }) => troubled.includes(status))) {
        troubles.set(stackKey(row), [...(troubles.get(stackKey(row)) ?? []), row]);
    }
    const kinds: Owner['kind'][] = ['service', 'database', 'compose', 'removed'];
    const ordered = [...stacks].sort(
        ([one, a], [other, b]) =>
            Number(troubles.has(other)) - Number(troubles.has(one)) ||
            kinds.indexOf(a.owner.kind) - kinds.indexOf(b.owner.kind) ||
            a.owner.name.localeCompare(b.owner.name),
    );

    const on = (name: string, machine: Machine) => `${name} on ${machine.name}`;

    return [
        {
            id: 'stack',
            label: 'Stack',
            key: stackKey,
            groups: [
                ...ordered.map(([key, { owner, machine }]) => ({ key, label: on(ownerLabel(owner), machine) })),
                ...machines.map((machine) => ({ key: `${machine.id}/${NONE}`, label: on(NO_STACK, machine) })),
                // Folded away while it is well; nobody can do much about it here.
                ...machines.map((machine) => ({
                    key: `${machine.id}/${HUB}`,
                    label: on('Rizzy Hub', machine),
                    collapsed: !rows.some(
                        (row) => row.machine.id === machine.id && row.owner?.kind === 'hub' && !isUp(row),
                    ),
                })),
            ],
            hides: ['stack', 'server'],
            title: ({ key, label }) => {
                const { owner, machine } = rows.find((row) => stackKey(row) === key) ?? {};
                return machine ? (
                    <span className="inline-flex flex-wrap items-baseline gap-x-1.5">
                        {owner ? (
                            <OwnerName owner={owner} linked={false} />
                        ) : (
                            <EntityName name={NO_STACK} fallback="containers" />
                        )}
                        <span className="font-normal text-fg-muted">on</span>
                        {machineName(machine)}
                    </span>
                ) : (
                    label
                );
            },
            detail: ({ key }) => {
                const stack = stacks.get(key);
                const ill = troubles.get(key) ?? [];
                return (
                    <span className="inline-flex flex-wrap items-center gap-x-4 gap-y-1">
                        {troubled
                            .map((status) => ({ status, count: ill.filter((row) => row.status === status).length }))
                            .filter(({ count }) => count > 0)
                            .map(({ status, count }) => (
                                <Status key={status} value={status} detail={String(count)} />
                            ))}
                        {stack?.owner.kind === 'compose' && !stack.owner.href && 'Compose project'}
                    </span>
                );
            },
            link: ({ key }) => {
                const owner = stacks.get(key)?.owner;
                return (
                    owner?.href && (
                        <Link href={owner.href} className="text-accent-ink hover:underline">
                            Open {owner.kind}
                        </Link>
                    )
                );
            },
        },
        {
            id: 'server',
            label: 'Server',
            key: (row) => row.machine.id,
            groups: serverGroups(machines, failed),
            title: ({ key }) => machines.filter((machine) => machine.id === key).map(machineName)[0],
            detail: ({ key }) =>
                isFailed(key, failed) ? notRead : machines.find((machine) => machine.id === key)?.runtime,
        },
        {
            id: 'state',
            label: 'State',
            key: (row) => row.status,
            groups: containerStatusOptions.map(({ value, label }) => ({ key: value, label })),
            format: (key) => statusLabel(key),
        },
        { id: 'image', label: 'Image', key: (row) => shortImage(row.image) },
    ];
}

/** How often a machine is read again while the hub works on something there. */
const BUSY_AGAIN_MS = 10_000;

const doing: Record<Action, string> = {
    start: 'starting',
    stop: 'stopping',
    restart: 'restarting',
    remove: 'removing',
};

export default function ContainersIndex() {
    const fleet = useFleet<Container>();
    const { machines, rows, waiting, failed } = fleet;
    const columns = useMemo(() => columnsFor(machines), [machines]);
    const groupings = groupingsFor(fleet);
    const [pending, setPending] = useState<ReadonlyMap<string, string>>(new Map());
    const [asking, setAsking] = useState<ReadonlySet<string>>(new Set());
    const key = (row: Row) => `${row.machine.id}/${row.id}`;

    const refresh = (which: Machine[]) => {
        setAsking(new Set(which.map((machine) => machine.id)));
        askAgain(which, ({ id }) => setAsking((current) => new Set([...current].filter((other) => other !== id))));
    };

    // Only the machine it is on is read again. A stop can take ten seconds, so others can go meanwhile.
    const act = (row: Row, action: Action) =>
        router.post(
            `/containers/${row.machine.id}/${encodeURIComponent(row.name)}/actions`,
            { action },
            {
                only: [answerOf(row.machine)],
                preserveScroll: true,
                preserveState: true,
                async: true,
                onStart: () => setPending((current) => new Map(current).set(key(row), doing[action])),
                onFinish: () => setPending((current) => new Map([...current].filter(([other]) => other !== key(row)))),
            },
        );

    const busy = [...new Set(rows.filter((row) => row.busy).map((row) => answerOf(row.machine)))].join();
    useEffect(() => {
        if (!busy) return;
        const { stop } = router.poll(BUSY_AGAIN_MS, {
            only: busy.split(','),
            // One failed answer must not cover the page with an error.
            onHttpException: ({ status }) => (status >= 500 ? false : undefined),
        });
        return stop;
    }, [busy]);

    const actions = (row: Row): { primary: RowAction; menu: RowAction[] } => {
        const called = calledName(row.name, row.display);
        const restart: RowAction = {
            label: 'Restart',
            confirm: `Restart ${called}? It doesn't answer until it is up again.`,
            reason: row.busy ?? row.no_restart,
            onSelect: () => act(row, 'restart'),
        };
        const start: RowAction = { label: 'Start', reason: row.busy, onSelect: () => act(row, 'start') };

        return {
            primary: isUp(row) ? restart : start,
            menu: [
                { label: 'Logs', icon: 'note', href: pageOf(row, 'logs') },
                {
                    label: 'Shell',
                    icon: 'code',
                    href: pageOf(row, 'terminal'),
                    reason: isUp(row) ? null : 'It has to run first.',
                },
                ...(row.owner?.href
                    ? [{ label: `Open ${row.owner.kind}`, icon: 'projects' as const, href: row.owner.href }]
                    : []),
                ...(isUp(row)
                    ? [
                          {
                              label: 'Stop',
                              icon: 'close' as const,
                              danger: true,
                              confirm: `Stop ${called}? What it serves is unreachable until it is started again.`,
                              reason: row.kept ?? row.busy,
                              onSelect: () => act(row, 'stop'),
                          },
                      ]
                    : []),
                {
                    label: 'Remove',
                    icon: 'delete',
                    danger: true,
                    confirm:
                        row.owner?.kind === 'service'
                            ? `Remove ${called}? ${row.owner.name} runs without it until its next deploy. Named volumes stay.`
                            : `Remove ${called}? It is stopped first. Named volumes stay, anything else it wrote is lost.`,
                    reason: row.kept ?? row.busy,
                    onSelect: () => act(row, 'remove'),
                },
            ],
        };
    };

    return (
        <AppLayout title="Containers">
            <PageHeader
                icon="containers"
                title="Containers"
                description="Everything Podman and Docker run on your machines, including what the hub didn't start."
                actions={
                    <Button
                        type="button"
                        variant="ghost"
                        disabled={asking.size > 0 || waiting.length > 0}
                        onClick={() => refresh(machines)}
                    >
                        {asking.size > 0 ? 'Refreshing…' : 'Refresh'}
                    </Button>
                }
            />
            <SectionNav section="containers" label="Containers" />
            <Waiting machines={waiting} />
            <DataList
                id="containers"
                label="Containers"
                noun={['container', 'containers']}
                rowId={key}
                columns={columns}
                groupings={groupings}
                initial={{ group: 'stack', sort: [{ id: 'name', desc: false }] }}
                source={{ kind: 'client', rows }}
                href={(row) => pageOf(row, 'logs')}
                pending={(row) => pending.get(key(row)) ?? null}
                actions={actions}
                expand={(row) => <ContainerDetails container={row} machine={row.machine} />}
                loading={waiting.length > 0}
                error={failures(fleet, 'containers', () => refresh(failed.map(({ machine }) => machine)))}
                empty={
                    <EmptyState icon="containers" title="No containers yet">
                        Deploy a service, or start one yourself: every container on your machines shows up here.
                    </EmptyState>
                }
            />
        </AppLayout>
    );
}
