import { Form, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import type { Enforcement } from '@/components/settings/PasswordLogins';
import ProviderList from '@/components/settings/ProviderList';
import type { ProviderRow } from '@/components/settings/ProviderList';
import SettingsTabs from '@/components/SettingsTabs';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import PageHeader from '@/components/ui/PageHeader';
import Reason from '@/components/ui/Reason';
import Time from '@/components/ui/Time';
import AppLayout from '@/layouts/AppLayout';

interface Account {
    uuid: string;
    name: string;
    email: string;
    you: boolean;
    linked: boolean;
    last_seen: string | null;
    created_at: string;
}

const columns: Column<Account>[] = [
    {
        id: 'name',
        label: 'Name',
        value: ({ name, you }) => (you ? `${name} (you)` : name),
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'email',
        label: 'Email',
        value: ({ email }) => email,
        cell: ({ email }) => <span className="wrap-anywhere">{email}</span>,
        searchable: true,
        sortable: true,
        mobile: 'secondary',
    },
    {
        id: 'linked',
        label: 'Provider linked',
        value: ({ linked }) => linked,
        filter: { kind: 'boolean' },
        nowrap: true,
    },
    {
        id: 'seen',
        label: 'Last seen',
        value: ({ last_seen }) => last_seen,
        cell: ({ last_seen }) =>
            last_seen ? <Time value={last_seen} /> : <span className="text-fg-muted">Not signed in</span>,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
        mobile: 'secondary',
    },
    {
        id: 'created',
        label: 'Created',
        value: ({ created_at }) => created_at,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
    },
];

export default function Accounts({
    accounts,
    providers,
    enforcement,
    redirect_uri,
}: {
    accounts: Account[];
    providers: ProviderRow[];
    enforcement: Enforcement;
    redirect_uri: string;
}) {
    const [adding, setAdding] = useState(false);
    const close = () => setAdding(false);
    const passwordsOff = enforcement.on;

    return (
        <AppLayout title="Accounts and sign-in">
            <PageHeader
                icon="settings"
                title="Accounts and sign-in"
                description="Every account can do everything here, servers included. Add one only for someone you would hand root to."
                actions={
                    <Button
                        type="button"
                        disabled={passwordsOff}
                        aria-describedby={passwordsOff ? 'no-new-accounts' : undefined}
                        onClick={() => setAdding(true)}
                    >
                        Add account
                    </Button>
                }
            />
            <SettingsTabs />
            {passwordsOff && (
                <Reason id="no-new-accounts">
                    Password logins are off, so a new account could never sign in to link a provider. Turn them on below
                    to add one.
                </Reason>
            )}
            <DataList
                id="hub-accounts"
                label="Accounts"
                noun={['account', 'accounts']}
                rowId={({ uuid }) => uuid}
                columns={columns}
                source={{ kind: 'client', rows: accounts }}
                actions={({ uuid, email, you }) => ({
                    menu: [
                        {
                            label: 'Delete',
                            icon: 'delete',
                            danger: true,
                            confirm: `Delete ${you ? 'your own account' : email}? Its startpage, passkeys and linked logins are lost, and it is signed out everywhere. Projects and servers stay.`,
                            reason: accounts.length === 1 ? 'The last account stays: nobody else could sign in.' : null,
                            onSelect: () => router.delete(`/settings/accounts/${uuid}`, { preserveScroll: true }),
                        },
                    ],
                })}
                empty={<EmptyState icon="user" title="No accounts" />}
            />
            <ProviderList providers={providers} enforcement={enforcement} redirectUri={redirect_uri} />

            <Dialog open={adding} onClose={close} title="Add account">
                <Form action="/settings/accounts" method="post" onSuccess={close} className="space-y-3">
                    {({ errors, processing }) => (
                        <>
                            <Field label="Name" name="name" maxLength={255} autoComplete="off" error={errors.name} />
                            <Field label="Email" name="email" type="email" autoComplete="off" error={errors.email} />
                            <Field
                                label="Password"
                                name="password"
                                type="password"
                                autoComplete="new-password"
                                error={errors.password}
                            />
                            <Field
                                label="Repeat password"
                                name="password_confirmation"
                                type="password"
                                autoComplete="new-password"
                                error={errors.password_confirmation}
                            />
                            <p className="text-xs text-fg-muted">
                                They need this password to unlock full access, even if they sign in with a provider.
                            </p>
                            <div className="flex justify-end gap-2">
                                <Button type="button" variant="ghost" onClick={close}>
                                    Cancel
                                </Button>
                                <Button disabled={processing}>{processing ? 'Adding…' : 'Add account'}</Button>
                            </div>
                        </>
                    )}
                </Form>
            </Dialog>
        </AppLayout>
    );
}
