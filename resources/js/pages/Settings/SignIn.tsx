import { router } from '@inertiajs/react';
import { useState } from 'react';

import PasswordLogins from '@/components/settings/PasswordLogins';
import type { Enforcement } from '@/components/settings/PasswordLogins';
import ProviderForm from '@/components/settings/ProviderForm';
import type { SsoProvider } from '@/components/settings/ProviderForm';
import SettingsTabs from '@/components/SettingsTabs';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import PageHeader from '@/components/ui/PageHeader';
import Status from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import { confirm } from '@/lib/confirm';

interface SsoIdentity {
    uuid: string;
    email: string | null;
    linked_at: string;
    last_used_at: string | null;
}

interface ProviderRow {
    provider: SsoProvider;
    /** How many hub accounts are linked. */
    accounts: number;
    /** The signed-in account's own link. */
    identity: SsoIdentity | null;
}

const columns: Column<ProviderRow>[] = [
    {
        id: 'name',
        label: 'Provider',
        value: ({ provider }) => provider.name,
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'status',
        label: 'On the login page',
        value: ({ provider }) => provider.enabled,
        cell: ({ provider }) => <Status value={provider.enabled ? 'on' : 'off'} />,
        filter: { kind: 'boolean' },
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'you',
        label: 'Your login there',
        value: ({ identity }) => (identity ? (identity.email ?? 'Linked') : null),
        cell: ({ identity }) =>
            identity ? (
                <Breakable>{identity.email ?? 'Linked'}</Breakable>
            ) : (
                <span className="text-fg-muted">Not linked</span>
            ),
        searchable: true,
        mobile: 'secondary',
    },
    {
        id: 'used',
        label: 'You last used it',
        value: ({ identity }) => identity?.last_used_at,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
    },
    {
        id: 'accounts',
        label: 'Linked accounts',
        value: ({ accounts }) => accounts,
        sortable: true,
        align: 'end',
    },
    {
        id: 'issuer',
        label: 'Issuer',
        value: ({ provider }) => provider.issuer,
        mono: true,
        visibility: 'optIn',
        searchable: true,
    },
    {
        id: 'client',
        label: 'Client ID',
        value: ({ provider }) => provider.client_id,
        mono: true,
        visibility: 'optIn',
    },
    { id: 'scopes', label: 'Scopes', value: ({ provider }) => provider.scopes, mono: true, visibility: 'optIn' },
    {
        id: 'linked',
        label: 'You linked it',
        value: ({ identity }) => identity?.linked_at,
        filter: { kind: 'date' },
        visibility: 'optIn',
    },
];

const RESTS_ON_IT = 'Password logins are off and rest on this provider.';

export default function SignIn({
    providers,
    enforcement,
    redirect_uri,
}: {
    providers: ProviderRow[];
    enforcement: Enforcement;
    redirect_uri: string;
}) {
    const [adding, setAdding] = useState(false);
    const [editing, setEditing] = useState<SsoProvider | null>(null);
    const [busy, setBusy] = useState<Record<string, string | null>>({});
    const add = (
        <Button type="button" onClick={() => setAdding(true)}>
            Add provider
        </Button>
    );

    const during = (uuid: string, status: string) => ({
        preserveScroll: true,
        async: true,
        onStart: () => setBusy((current) => ({ ...current, [uuid]: status })),
        onFinish: () => setBusy((current) => ({ ...current, [uuid]: null })),
    });
    const link = ({ provider }: ProviderRow) => router.post(`/settings/sso-providers/${provider.uuid}/identities`);
    const test = ({ provider }: ProviderRow) =>
        router.post(`/settings/sso-providers/${provider.uuid}/checks`, {}, during(provider.uuid, 'checking'));
    const turn = ({ provider }: ProviderRow, enabled: boolean) =>
        router.put(
            `/settings/sso-providers/${provider.uuid}`,
            {
                name: provider.name,
                issuer: provider.issuer,
                client_id: provider.client_id,
                scopes: provider.scopes,
                button_label: provider.button_label,
                enabled,
            },
            { preserveScroll: true },
        );
    const unlink = async ({ provider, identity }: ProviderRow) => {
        const question = `Unlink your ${provider.name} login? It stops opening your account.`;
        if (identity && (await confirm(question, { action: 'Unlink' }))) {
            router.delete(`/settings/sso-identities/${identity.uuid}`, { preserveScroll: true });
        }
    };
    const lost = (accounts: number) => {
        if (accounts === 0) return '';
        const who = accounts === 1 ? '1 linked account loses' : `${accounts} linked accounts lose`;
        return ` ${who} this way to sign in.${enforcement.on ? ' Password logins are off.' : ' Passwords keep working.'}`;
    };

    return (
        <AppLayout title="Sign-in">
            <PageHeader
                icon="settings"
                title="Settings"
                description="A provider signs you in to the startpage. Full access still asks for your password, a code or a passkey."
                actions={providers.length > 0 && add}
            />
            <SettingsTabs />
            <DataList
                id="sso-providers"
                label="Sign-in providers"
                noun={['provider', 'providers']}
                rowId={({ provider }) => provider.uuid}
                columns={columns}
                initial={{ sort: [{ id: 'name', desc: false }] }}
                source={{ kind: 'client', rows: providers }}
                pending={({ provider }) => busy[provider.uuid] ?? null}
                actions={(row) => {
                    const { provider, identity, accounts } = row;
                    const rests = provider.required_since ? RESTS_ON_IT : null;
                    const testing = {
                        label: 'Test connection',
                        icon: 'activity' as const,
                        onSelect: () => test(row),
                    };

                    return {
                        primary: identity
                            ? testing
                            : {
                                  label: 'Link my account',
                                  icon: 'link' as const,
                                  onSelect: () => link(row),
                                  reason: provider.enabled ? null : 'Turn the provider on first.',
                              },
                        menu: [
                            !identity && testing,
                            { label: 'Edit', icon: 'note', onSelect: () => setEditing(provider) },
                            provider.enabled
                                ? {
                                      label: 'Turn off',
                                      icon: 'close',
                                      confirm: `Turn off ${provider.name}? Its button leaves the login page.${lost(accounts)}`,
                                      reason: rests,
                                      onSelect: () => turn(row, false),
                                  }
                                : { label: 'Turn on', icon: 'check', onSelect: () => turn(row, true) },
                            identity && {
                                label: 'Unlink my account',
                                icon: 'link',
                                reason: rests,
                                onSelect: () => void unlink(row),
                            },
                            {
                                label: 'Remove',
                                icon: 'delete',
                                danger: true,
                                confirm: `Remove ${provider.name}?${lost(accounts)}`,
                                reason: rests,
                                onSelect: () =>
                                    router.delete(`/settings/sso-providers/${provider.uuid}`, { preserveScroll: true }),
                            },
                        ],
                    };
                }}
                empty={
                    <EmptyState icon="sso" title="Only passwords open the hub">
                        <p>Add an OpenID Connect provider, such as Authentik, then link your account to it.</p>
                        <div className="mt-4">{add}</div>
                    </EmptyState>
                }
            />
            {(providers.length > 0 || enforcement.on) && <PasswordLogins {...enforcement} />}

            <Dialog open={adding} onClose={() => setAdding(false)} title="Add provider">
                <ProviderForm redirectUri={redirect_uri} onClose={() => setAdding(false)} />
            </Dialog>
            <Dialog open={editing !== null} onClose={() => setEditing(null)} title={`Edit ${editing?.name ?? ''}`}>
                {editing && (
                    <ProviderForm provider={editing} redirectUri={redirect_uri} onClose={() => setEditing(null)} />
                )}
            </Dialog>
        </AppLayout>
    );
}
