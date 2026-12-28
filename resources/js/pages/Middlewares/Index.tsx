import { Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { hostsWhere } from '@/components/network/domains';
import MiddlewareForm from '@/components/network/MiddlewareForm';
import type { MiddlewareOptions } from '@/components/network/MiddlewareForm';
import { groupLabel, groupOf, kindLabel } from '@/components/network/middlewares';
import type { MiddlewareGroup, MiddlewareKind } from '@/components/network/middlewares';
import { usePending } from '@/components/network/usePending';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import Status from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';

interface Row {
    /** Null for one the hub brings along. */
    uuid: string | null;
    value: string;
    name: string;
    kind: MiddlewareKind;
    /** Its options can be used. */
    readable: boolean;
    summary: string | null;
    options: MiddlewareOptions | null;
    hosts: { uuid: string; hostname: string; service: { uuid: string; name: string } | null }[];
    created_at: string | null;
}

const kinds = Object.keys(kindLabel) as MiddlewareKind[];

const columns: Column<Row>[] = [
    { id: 'name', label: 'Name', value: (row) => row.name, visibility: 'required', searchable: true, sortable: true },
    {
        id: 'kind',
        label: 'Kind',
        value: (row) => kindLabel[row.kind],
        filter: {
            kind: 'multi',
            options: [...new Set(kinds.map((kind) => kindLabel[kind]))].map((label) => ({ value: label, label })),
        },
        searchable: true,
        sortable: true,
        nowrap: true,
        mobile: 'secondary',
    },
    {
        id: 'summary',
        label: 'What it does',
        value: (row) => row.summary,
        cell: (row) =>
            row.readable ? (
                <span className="wrap-anywhere">{row.summary}</span>
            ) : (
                <Status value="unreadable" detail="save it again" />
            ),
        searchable: true,
        mobile: 'secondary',
    },
    {
        id: 'hosts',
        label: 'Used by',
        value: (row) => row.hosts.length,
        cell: ({ hosts, value }) =>
            hosts.length === 0 ? (
                <span className="text-fg-muted">No host</span>
            ) : (
                <Link
                    href={hostsWhere('middlewares', value)}
                    title={hosts.map(({ hostname }) => hostname).join(', ')}
                    className="tap text-accent-ink hover:underline"
                >
                    {hosts.length === 1 ? '1 host' : `${hosts.length} hosts`}
                </Link>
            ),
        searchable: (row) => row.hosts.map(({ hostname }) => hostname).join(' '),
        sortable: true,
        nowrap: true,
    },
    {
        id: 'added',
        label: 'Added',
        value: (row) => row.created_at,
        sortable: true,
        visibility: 'optIn',
        nowrap: true,
    },
];

const byGroup: ListGrouping<Row> = {
    id: 'group',
    label: 'Purpose',
    key: (row) => groupOf[row.kind],
    groups: (['access', 'traffic', 'paths', 'headers'] satisfies MiddlewareGroup[]).map((key) => ({
        key,
        label: groupLabel[key],
    })),
};

/** Why one can't be removed. */
function keptFor({ uuid, hosts }: Row): string | null {
    if (!uuid) return 'It comes with the hub.';
    if (hosts.length === 0) return null;
    const [first, ...others] = hosts;
    const more = others.length > 0 ? ` and ${others.length} more` : '';
    return `${first.hostname}${more} ${others.length > 0 ? 'use' : 'uses'} it. Take it off there first.`;
}

export default function MiddlewaresIndex({ middlewares }: { middlewares: Row[] }) {
    // Stays while the dialog closes, so its title doesn't go first.
    const [edited, setEdited] = useState<Row | null>(null);
    const [open, setOpen] = useState(false);
    const [pending, during] = usePending();
    const show = (row: Row | null) => {
        setEdited(row);
        setOpen(true);
    };

    return (
        <AppLayout title="Middlewares">
            <PageHeader
                icon="middlewares"
                title="Middlewares"
                description="What a request goes through before it reaches an app. Tick them in the form of a domain or an outside route."
                actions={
                    <Button type="button" icon="add" onClick={() => show(null)}>
                        Add a middleware
                    </Button>
                }
            />
            <SectionNav section="network" label="Network" />
            <p className="max-w-prose text-sm text-fg-muted">
                The Authentik sign-in stands first in the same form. It is set up under{' '}
                <Link href="/sso" className="text-accent-ink hover:underline">
                    Single sign-on
                </Link>
                .
            </p>
            <DataList
                id="middlewares"
                label="Middlewares"
                noun={['middleware', 'middlewares']}
                rowId={(row) => row.value}
                columns={columns}
                groupings={[byGroup]}
                initial={{ group: 'group', sort: [{ id: 'name', desc: false }] }}
                source={{ kind: 'client', rows: middlewares }}
                pending={(row) => pending(row.value)}
                actions={(row) => ({
                    menu: [
                        {
                            label: 'Edit',
                            icon: 'note',
                            reason: row.uuid ? null : 'It comes with the hub and has nothing to set.',
                            onSelect: () => show(row),
                        },
                        {
                            label: 'Remove',
                            icon: 'delete',
                            danger: true,
                            confirm: `Remove ${row.name}? No host uses it.`,
                            reason: keptFor(row),
                            onSelect: () => router.delete(`/middlewares/${row.uuid}`, during(row.value, 'removing')),
                        },
                    ],
                })}
                empty={
                    <EmptyState icon="middlewares" title="No middlewares yet">
                        <p>Add one, then tick it in the form of a domain or an outside route.</p>
                    </EmptyState>
                }
            />
            <Dialog
                open={open}
                onClose={() => setOpen(false)}
                title={edited ? `Edit ${edited.name}` : 'Add a middleware'}
                description={
                    edited
                        ? edited.hosts.length > 0
                            ? `${kindLabel[edited.kind]}. A change reaches ${edited.hosts.length === 1 ? edited.hosts[0].hostname : `all ${edited.hosts.length} hosts that use it`} at once.`
                            : `${kindLabel[edited.kind]}. No host uses it yet.`
                        : 'It does nothing until a domain or an outside route uses it.'
                }
            >
                <MiddlewareForm
                    middleware={edited?.uuid ? { ...edited, uuid: edited.uuid } : undefined}
                    onClose={() => setOpen(false)}
                />
            </Dialog>
        </AppLayout>
    );
}
