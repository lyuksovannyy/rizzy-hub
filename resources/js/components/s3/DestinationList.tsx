import { router } from '@inertiajs/react';
import type { ReactNode } from 'react';

import MachineName, { machineName } from '@/components/servers/MachineName';
import Breakable from '@/components/ui/Breakable';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import Status, { statusLabel } from '@/components/ui/Status';
import { usePending } from '@/lib/pending';
import type { DestinationRow } from '@/types/inventories';

const UNTESTED = 'not-tested-yet';
const OUTSIDE = 'Outside the hub';
const statuses = ['failed', UNTESTED, 'ok'];

/** The hub stores `new` for one nobody has tested, which elsewhere means not deployed. */
const statusOf = ({ status }: DestinationRow) => (status === 'new' ? UNTESTED : status);
const placeOf = ({ server, warning }: DestinationRow) => (server || warning ? machineName(server) : OUTSIDE);

/** What went wrong, without the address the client repeats in front of it: the row already has that. */
const reasonOf = (detail: string) => detail.replace(/^error sending request for url \([^)]*\): /, '');

/** Kept on one line while it is short: the reason of a failed test would take its room in the table. */
const Address = ({ children }: { children: string }) =>
    children.length <= 30 ? (
        <span className="max-md:wrap-anywhere md:whitespace-nowrap">{children}</span>
    ) : (
        <Breakable>{children}</Breakable>
    );

const columns: Column<DestinationRow>[] = [
    {
        id: 'name',
        label: 'Destination',
        value: ({ name }) => name,
        visibility: 'required',
        searchable: true,
    },
    {
        id: 'status',
        label: 'Status',
        value: statusOf,
        cell: (row) => (
            <span className="block space-y-1">
                <Status value={statusOf(row)} kind="check" />
                {row.status === 'failed' && row.status_detail && (
                    <span className="block max-w-prose text-xs text-danger">
                        <Breakable>{reasonOf(row.status_detail)}</Breakable>
                    </span>
                )}
            </span>
        ),
        filter: { kind: 'multi', options: statuses.map((value) => ({ value, label: statusLabel(value, 'check') })) },
        mobile: 'secondary',
    },
    {
        id: 'address',
        label: 'Bucket',
        value: ({ endpoint, bucket }) => `${endpoint}/${bucket}`,
        cell: ({ endpoint, bucket }) => (
            <span className="block">
                <Address>{bucket}</Address>
                <span className="block text-xs text-fg-muted">
                    <Address>{endpoint.replace(/^https:\/\//, '')}</Address>
                </span>
            </span>
        ),
        searchable: true,
        mono: true,
        mobile: 'secondary',
    },
    {
        id: 'place',
        label: 'Runs on',
        value: placeOf,
        cell: (row) => (
            <span className="block space-y-1">
                {row.server || row.warning ? <MachineName server={row.server} /> : OUTSIDE}
                {row.warning && (
                    <span className="block text-xs text-warning" title={row.warning}>
                        Copies of what runs there are lost with it
                    </span>
                )}
            </span>
        ),
        filter: { kind: 'multi' },
        searchable: true,
    },
    {
        id: 'checked',
        label: 'Tested',
        // An edit undoes the test, so its date says nothing about what is stored now.
        value: (row) => (statusOf(row) === UNTESTED ? null : row.checked_at),
        filter: { kind: 'date' },
        nowrap: true,
    },
    { id: 'region', label: 'Region', value: ({ region }) => region, mono: true, visibility: 'optIn' },
    { id: 'key', label: 'Access key', value: ({ access_key }) => access_key, mono: true, visibility: 'optIn' },
    {
        id: 'style',
        label: 'Path-style URLs',
        value: ({ path_style }) => path_style,
        filter: { kind: 'boolean' },
        visibility: 'optIn',
    },
    {
        id: 'added',
        label: 'Added',
        value: ({ created_at }) => created_at,
        filter: { kind: 'date' },
        nowrap: true,
        visibility: 'optIn',
    },
];

const lost = ({ only_copies: count }: DestinationRow) =>
    count === 0
        ? ''
        : count === 1
          ? " 1 backup is only there, and the hub can't restore it any more."
          : ` ${count} backups are only there, and the hub can't restore them any more.`;

/** Every destination, in the order backups are written. */
export default function DestinationList({
    destinations,
    onEdit,
    empty,
}: {
    destinations: DestinationRow[];
    onEdit: (destination: DestinationRow) => void;
    empty: ReactNode;
}) {
    const [pending, during] = usePending();

    return (
        <DataList
            id="s3"
            label="S3 destinations"
            noun={['destination', 'destinations']}
            rowId={({ uuid }) => uuid}
            columns={columns}
            order={{
                label: 'Priority',
                onMove: ({ uuid }, position) =>
                    router.put(`/s3/${uuid}/priority`, { position }, { preserveScroll: true }),
            }}
            source={{ kind: 'client', rows: destinations }}
            pending={({ uuid }) => pending[uuid] ?? null}
            actions={(row) => ({
                primary: {
                    label: 'Test',
                    onSelect: () => router.post(`/s3/${row.uuid}/checks`, {}, during(row.uuid, 'checking')),
                },
                menu: [
                    { label: 'Edit', icon: 'note', onSelect: () => onEdit(row) },
                    row.garage && { label: 'Open Garage', icon: 'apps', href: '/apps/garage' },
                    {
                        label: 'Remove',
                        icon: 'delete',
                        danger: true,
                        confirm: row.garage
                            ? `Remove ${row.name} from the hub? No more backups go there, but Garage keeps running on ${row.server?.name} and the hub can't uninstall it afterwards. To take it off the server, use Uninstall on Garage's page under Supported services.${lost(row)}`
                            : `Remove ${row.name} from the hub? No more backups go there. The bucket and what is in it stay where they are.${lost(row)}`,
                        onSelect: () => router.delete(`/s3/${row.uuid}`, during(row.uuid, 'removing')),
                    },
                ],
            })}
            empty={empty}
        />
    );
}
