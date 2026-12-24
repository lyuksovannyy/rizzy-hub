import { router } from '@inertiajs/react';
import { useState } from 'react';
import type { FormEvent } from 'react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import Reason from '@/components/ui/Reason';
import Time from '@/components/ui/Time';
import { passkeysSupported, registerPasskey } from '@/lib/passkeys';

export interface Passkey {
    uuid: string;
    name: string;
    last_used_at: string | null;
    created_at: string;
}

const columns: Column<Passkey>[] = [
    {
        id: 'name',
        label: 'Name',
        value: ({ name }) => name,
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'used',
        label: 'Last used',
        value: ({ last_used_at }) => last_used_at,
        cell: ({ last_used_at }) =>
            last_used_at ? <Time value={last_used_at} /> : <span className="text-fg-muted">Never used</span>,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
        mobile: 'secondary',
    },
    {
        id: 'created',
        label: 'Added',
        value: ({ created_at }) => created_at,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
    },
];

export default function PasskeyList({ passkeys }: { passkeys: Passkey[] }) {
    const [adding, setAdding] = useState(false);
    const supported = passkeysSupported();
    const add = (
        <Button
            variant="ghost"
            type="button"
            disabled={!supported}
            aria-describedby={supported ? undefined : 'no-passkeys'}
            onClick={() => setAdding(true)}
        >
            Add passkey
        </Button>
    );

    return (
        <section aria-labelledby="passkeys-title" className="space-y-3">
            <div className="flex flex-wrap items-center gap-3">
                <div className="min-w-0 flex-1 basis-64">
                    <h2 id="passkeys-title" className="text-base font-medium">
                        Passkeys
                    </h2>
                    <p className="text-sm text-fg-muted">The fastest way to unlock.</p>
                </div>
                {passkeys.length > 0 && add}
            </div>
            {!supported && (
                <Reason id="no-passkeys">
                    Passkeys need HTTPS or localhost, and APP_URL set to the address you use.
                </Reason>
            )}
            <DataList
                id="passkeys"
                label="Passkeys"
                noun={['passkey', 'passkeys']}
                rowId={({ uuid }) => uuid}
                columns={columns}
                source={{ kind: 'client', rows: passkeys }}
                actions={({ uuid, name }) => ({
                    menu: [
                        {
                            label: 'Remove',
                            icon: 'delete',
                            danger: true,
                            confirm: `Remove the passkey ${name}? It stops unlocking the hub. Your password still does.`,
                            onSelect: () => router.delete(`/passkeys/${uuid}`, { preserveScroll: true }),
                        },
                    ],
                })}
                empty={
                    <EmptyState icon="unlock" title="No passkeys yet">
                        <p>Unlock with a fingerprint, a face or a security key instead of your password.</p>
                        <div className="mt-4">{add}</div>
                    </EmptyState>
                }
            />
            <Dialog open={adding} onClose={() => setAdding(false)} title="Add passkey">
                <NewPasskey onClose={() => setAdding(false)} />
            </Dialog>
        </section>
    );
}

function NewPasskey({ onClose }: { onClose: () => void }) {
    const [error, setError] = useState<string>();
    const [name, setName] = useState('');
    const [saving, setSaving] = useState(false);

    const save = async (event: FormEvent<HTMLFormElement>) => {
        event.preventDefault();
        setError(undefined);
        setSaving(true);
        try {
            const result = await registerPasskey(name.trim() || 'Passkey');
            if (result.ok) {
                onClose();
                router.reload();
            } else {
                setError(result.message ?? 'The passkey was not saved.');
            }
        } catch (failure) {
            setError(failure instanceof Error ? failure.message : 'The passkey was not saved.');
        }
        setSaving(false);
    };

    return (
        <form onSubmit={(event) => void save(event)} className="space-y-3">
            <Field
                label="Name (optional)"
                placeholder="MacBook"
                maxLength={100}
                value={name}
                onChange={(event) => setName(event.target.value)}
                error={error}
            />
            <div className="flex justify-end gap-2">
                <Button type="button" variant="ghost" onClick={onClose}>
                    Cancel
                </Button>
                <Button disabled={saving}>{saving ? 'Waiting for the browser…' : 'Add passkey'}</Button>
            </div>
        </form>
    );
}
