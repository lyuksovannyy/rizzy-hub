import { router } from '@inertiajs/react';

import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import { confirm } from '@/lib/confirm';

export interface OpenSession {
    id: string;
    device: string;
    ip: string | null;
    last_seen: string;
    current: boolean;
}

const columns: Column<OpenSession>[] = [
    {
        id: 'device',
        label: 'Device',
        value: ({ device, current }) => (current ? `${device} (this one)` : device),
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'ip',
        label: 'IP address',
        value: ({ ip }) => ip,
        mono: true,
        searchable: true,
        sortable: true,
        mobile: 'secondary',
    },
    {
        id: 'seen',
        label: 'Last seen',
        value: ({ last_seen }) => last_seen,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
        mobile: 'secondary',
    },
];

/** Where this account is signed in. `null` when the hub doesn't keep sessions in its database. */
export default function SessionList({ sessions }: { sessions: OpenSession[] | null }) {
    const others = sessions?.filter(({ current }) => !current).length ?? 0;
    const endOthers = async () => {
        const question = `Sign out ${others === 1 ? 'the other session' : `the ${others} other sessions`}? Browsers that remember you have to log in again too.`;
        if (await confirm(question, { action: 'Sign out' })) {
            router.delete('/settings/sessions', { preserveScroll: true });
        }
    };

    return (
        <section aria-labelledby="sessions-title" className="space-y-3">
            <div className="flex flex-wrap items-center gap-3">
                <div className="min-w-0 flex-1 basis-64">
                    <h2 id="sessions-title" className="text-base font-medium">
                        Sessions
                    </h2>
                    <p className="text-sm text-fg-muted">Browsers signed in to your account.</p>
                </div>
                {others > 0 && (
                    <Button variant="ghost" type="button" onClick={() => void endOthers()}>
                        Sign out all others
                    </Button>
                )}
            </div>
            <DataList
                id="sessions"
                label="Sessions"
                noun={['session', 'sessions']}
                rowId={({ id }) => id}
                columns={columns}
                source={{ kind: 'client', rows: sessions ?? [] }}
                actions={({ id, device, current }) => ({
                    primary: current
                        ? null
                        : {
                              label: 'Sign out',
                              confirm: `Sign out ${device}? Terminals open there close, and no other browser will be remembered after its session ends.`,
                              onSelect: () => router.delete(`/settings/sessions/${id}`, { preserveScroll: true }),
                          },
                })}
                empty={
                    <EmptyState icon="user" title="Sessions can't be listed">
                        The hub lists them only with SESSION_DRIVER=database.
                    </EmptyState>
                }
            />
        </section>
    );
}
