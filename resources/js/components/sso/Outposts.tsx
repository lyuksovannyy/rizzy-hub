import { router } from '@inertiajs/react';
import { useState } from 'react';

import { MachineName } from '@/components/apps/parts';
import AddOutpostsDialog, { outpostsBlocked } from '@/components/sso/AddOutpostsDialog';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping, RowActions } from '@/components/ui/list/DataList';
import Reason from '@/components/ui/Reason';
import Status, { statusLabel } from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { usePending } from '@/lib/pending';
import { useFollow } from '@/lib/useFollow';
import type { OutpostOverview, OutpostRow } from '@/types/outposts';

/** What needs a look comes first. */
const statuses: OutpostRow['status'][] = [
    'unreachable',
    'failed',
    'new',
    'stopped',
    'installing',
    'deploying',
    'removing',
    'running',
];
const moving = ['installing', 'deploying', 'removing'];

const columns: Column<OutpostRow>[] = [
    {
        id: 'server',
        label: 'Server',
        value: ({ server }) => server.name,
        cell: ({ server }) => <MachineName machine={server} />,
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'state',
        label: 'State',
        value: ({ status }) => status,
        cell: ({ status, reason }) => (
            <span className="block space-y-1">
                <Status value={status} />
                {reason && (
                    <span className="block max-w-prose text-xs text-fg-muted">
                        <Breakable>{reason}</Breakable>
                    </span>
                )}
            </span>
        ),
        filter: { kind: 'multi', options: statuses.map((value) => ({ value, label: statusLabel(value) })) },
        sortable: true,
        sortValue: ({ status }) => statuses.indexOf(status),
        mobile: 'secondary',
    },
    {
        id: 'guards',
        label: 'Guarded hosts',
        value: ({ guards, expects }) => [...guards, ...expects],
        cell: (row) => <Hosts row={row} />,
        filter: { kind: 'multi' },
        searchable: true,
        mobile: 'secondary',
    },
    {
        id: 'version',
        label: 'Version',
        value: ({ version }) => version,
        filter: { kind: 'multi' },
        mono: true,
        nowrap: true,
        sortable: true,
    },
    {
        id: 'answered',
        label: 'Last answer',
        value: ({ answered_at }) => answered_at,
        cell: ({ answered_at }) =>
            answered_at ? <Time value={answered_at} /> : <span className="text-fg-muted">Never</span>,
        filter: { kind: 'date' },
        nowrap: true,
        sortable: true,
    },
    {
        id: 'added',
        label: 'Added',
        value: ({ created_at }) => created_at,
        filter: { kind: 'date' },
        nowrap: true,
        sortable: true,
        visibility: 'optIn',
    },
];

const groupings: ListGrouping<OutpostRow>[] = [
    {
        id: 'state',
        label: 'State',
        key: ({ status }) => status,
        groups: statuses.map((key) => ({ key, label: statusLabel(key) })),
        // The column also says why.
        hides: [],
    },
];

/** What brings one back that doesn't run. One that answered before may just be out of reach. */
function deployLabel({ status, answered_at }: OutpostRow): string | null {
    if (status === 'new') return 'Deploy';
    if (status === 'stopped') return 'Start';

    return status === 'failed' || (status === 'unreachable' && !answered_at) ? 'Deploy again' : null;
}

const SHOWN_HOSTS = 3;

function Hosts({ row: { guards, expects } }: { row: OutpostRow }) {
    if (guards.length + expects.length === 0) return <span className="text-fg-muted">None yet</span>;

    return (
        <span className="block space-y-0.5">
            {guards.slice(0, SHOWN_HOSTS).map((host) => (
                <span key={host} className="block font-mono">
                    <Breakable>{host}</Breakable>
                </span>
            ))}
            {guards.length > SHOWN_HOSTS && (
                <span className="block text-xs text-fg-muted" title={guards.slice(SHOWN_HOSTS).join(', ')}>
                    and {guards.length - SHOWN_HOSTS} more
                </span>
            )}
            {expects.length > 0 && (
                <span className="block text-xs text-fg-muted">
                    Takes over <Breakable>{expects.join(', ')}</Breakable>
                </span>
            )}
        </span>
    );
}

/** "a, b and c". */
const listed = (names: string[]) =>
    names.length < 2 ? (names[0] ?? '') : `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`;

function removal({ server, guards, status }: OutpostRow, core: string): string {
    if (guards.length === 0) return `Remove the outpost on ${server.name}? It guards nothing.`;
    const one = guards.length === 1;
    const meanwhile =
        status === 'running'
            ? `${one ? 'stays' : 'stay'} behind the sign-in all the while`
            : `${one ? 'answers' : 'answer'} 503 until then`;

    return `Remove the outpost on ${server.name}? ${listed(guards)} ${one ? 'moves' : 'move'} back to ${core} first and ${meanwhile}.`;
}

function forgetting({ server, guards }: OutpostRow): string {
    const hosts = guards.length === 0 ? '' : ` Until the proxy there answers again, ${listed(guards)} can't be moved.`;

    return `Take the outpost on ${server.name} out of the hub? Do this only when the server is gone for good: its container isn't touched, but loses its access to Authentik.${hosts}`;
}

/** The outposts of Authentik on other servers. */
export default function Outposts({ outposts }: { outposts: OutpostOverview | null }) {
    const [adding, setAdding] = useState(false);
    const [pending, during] = usePending();
    useFollow(
        outposts?.rows.some(
            (row) => moving.includes(row.status) || (row.status === 'running' && row.expects.length > 0),
        ) ?? false,
        ['outposts'],
    );

    // Before Authentik's setup is ready its own card says what to do.
    if (!outposts || (outposts.blocked && outposts.rows.length === 0)) return null;

    const blocked = outpostsBlocked(outposts);
    const add = (
        <Button type="button" variant="ghost" icon="add" reason={blocked} onClick={() => setAdding(true)}>
            Add outpost
        </Button>
    );
    const actionsOf = (row: OutpostRow): RowActions => {
        const busy = moving.includes(row.status) ? 'Wait for the running operation to finish.' : null;

        const deploy = deployLabel(row);

        return {
            primary: deploy
                ? {
                      label: deploy,
                      onSelect: () =>
                          router.post(`/services/${row.service}/deployments`, {}, during(row.uuid, 'deploying')),
                  }
                : undefined,
            menu: [
                { label: 'Open the service', icon: 'projects', href: `/services/${row.service}` },
                {
                    label: 'Remove',
                    icon: 'delete',
                    danger: true,
                    confirm: removal(row, outposts.core_name),
                    reason: busy,
                    onSelect: () => router.delete(`/outposts/${row.uuid}`, during(row.uuid, 'removing')),
                },
                ['unreachable', 'failed'].includes(row.status) && {
                    label: 'Take out of the hub',
                    icon: 'delete',
                    danger: true,
                    confirm: forgetting(row),
                    onSelect: () =>
                        router.delete(`/outposts/${row.uuid}`, {
                            ...during(row.uuid, 'removing'),
                            data: { forget: true },
                        }),
                },
            ],
        };
    };

    return (
        <section aria-labelledby="outposts-title" className="space-y-3">
            <div className="flex flex-wrap items-start gap-x-4 gap-y-2">
                <div className="min-w-0 flex-1 basis-64 space-y-1">
                    <h2 id="outposts-title" className="text-base font-medium">
                        Outposts
                    </h2>
                    <p className="max-w-prose text-sm text-fg-muted">
                        The proxy beside an outpost asks it who is signed in. Every other proxy asks{' '}
                        {outposts.core_name} itself. If an outpost stops, its hosts answer 503.
                    </p>
                </div>
                {outposts.rows.length > 0 && (
                    <div className="max-w-xs space-y-1.5 sm:text-right">
                        {add}
                        {blocked && <Reason>{blocked}</Reason>}
                    </div>
                )}
            </div>
            <DataList
                id="outposts"
                label="Outposts"
                noun={['outpost', 'outposts']}
                rowId={({ uuid }) => uuid}
                columns={columns}
                groupings={groupings}
                initial={{ group: 'state', sort: [{ id: 'server', desc: false }] }}
                source={{ kind: 'client', rows: outposts.rows }}
                href={(row) => `/services/${row.service}`}
                pending={({ uuid }) => pending[uuid] ?? null}
                actions={actionsOf}
                empty={
                    <EmptyState icon="sso" title="No outposts yet">
                        <p>
                            Add one to a server whose proxy guards hosts. Without it that proxy asks{' '}
                            {outposts.core_name} across the network about every request.
                        </p>
                        <div className="mt-4 space-y-2">
                            {add}
                            {blocked && <Reason>{blocked}</Reason>}
                        </div>
                    </EmptyState>
                }
            />
            <AddOutpostsDialog outposts={outposts} open={adding} onClose={() => setAdding(false)} />
        </section>
    );
}
