import { router } from '@inertiajs/react';
import type { ReactNode } from 'react';

import type { KindOption } from '@/components/git/ProviderDialog';
import Breakable from '@/components/ui/Breakable';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import { usePending } from '@/lib/pending';
import type { GitAccountRow } from '@/types/inventories';

/** The Git accounts the hub deploys from. */
export default function AccountList({
    accounts,
    kinds,
    empty,
}: {
    accounts: GitAccountRow[];
    kinds: KindOption[];
    empty: ReactNode;
}) {
    const [pending, during] = usePending();
    const labelOf = (kind: string) => kinds.find(({ value }) => value === kind)?.label ?? kind;
    const columns: Column<GitAccountRow>[] = [
        {
            id: 'name',
            label: 'Name',
            value: ({ name }) => name,
            visibility: 'required',
            searchable: true,
            sortable: true,
        },
        {
            id: 'account',
            label: 'Signed in as',
            value: ({ account }) => account,
            searchable: true,
            sortable: true,
            mobile: 'secondary',
        },
        {
            id: 'kind',
            label: 'Provider',
            value: ({ kind }) => kind,
            filter: { kind: 'select', options: kinds },
            searchable: ({ kind }) => labelOf(kind),
            sortable: true,
            nowrap: true,
        },
        {
            id: 'address',
            label: 'Address',
            value: ({ base_url }) => base_url,
            cell: ({ base_url }) => (
                <a href={base_url} target="_blank" rel="noreferrer" className="hover:underline">
                    <Breakable>{base_url.replace(/^https?:\/\//, '')}</Breakable>
                    <span className="sr-only"> (opens in a new tab)</span>
                </a>
            ),
            searchable: true,
            sortable: true,
            mono: true,
            mobile: 'secondary',
        },
        {
            id: 'services',
            label: 'Services',
            value: ({ services }) => services,
            filter: { kind: 'number' },
            sortable: true,
            align: 'end',
        },
        {
            id: 'connected',
            label: 'Connected',
            value: ({ created_at }) => created_at,
            filter: { kind: 'date' },
            sortable: true,
            nowrap: true,
        },
    ];

    return (
        <DataList
            id="git-providers"
            label="Git accounts"
            noun={['account', 'accounts']}
            rowId={({ uuid }) => uuid}
            columns={columns}
            groupings={[
                {
                    id: 'kind',
                    label: 'Provider',
                    key: ({ kind }) => kind,
                    groups: kinds.map(({ value, label }) => ({ key: value, label })),
                },
            ]}
            initial={{
                group: new Set(accounts.map(({ kind }) => kind)).size > 1 ? 'kind' : null,
                sort: [{ id: 'name', desc: false }],
            }}
            source={{ kind: 'client', rows: accounts }}
            pending={({ uuid }) => pending[uuid] ?? null}
            actions={({ uuid, name, services }) => ({
                menu: [
                    {
                        label: 'Disconnect',
                        icon: 'close',
                        danger: true,
                        confirm: `Disconnect ${name}? The hub forgets its token. Nothing deploys from it until you connect it again.`,
                        reason:
                            services === 0
                                ? null
                                : services === 1
                                  ? '1 service deploys from it. Detach it first.'
                                  : `${services} services deploy from it. Detach them first.`,
                        onSelect: () => router.delete(`/git/${uuid}`, during(uuid, 'removing')),
                    },
                ],
            })}
            empty={empty}
        />
    );
}
