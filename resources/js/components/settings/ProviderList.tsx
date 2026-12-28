import { Link, router } from '@inertiajs/react';
import { useState } from 'react';

import PasswordLogins from '@/components/settings/PasswordLogins';
import type { Enforcement } from '@/components/settings/PasswordLogins';
import ProviderForm from '@/components/settings/ProviderForm';
import type { SsoProvider } from '@/components/settings/ProviderForm';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import Dialog, { DialogFor } from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import SectionHeader from '@/components/ui/SectionHeader';
import Status from '@/components/ui/Status';
import { confirm } from '@/lib/confirm';

interface SsoIdentity {
    uuid: string;
    email: string | null;
    linked_at: string;
    last_used_at: string | null;
}

export interface ProviderRow {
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
];

const RESTS_ON_IT = 'Password logins are off and rest on this provider.';

/** The providers that sign people in, and whether passwords still do. */
export default function ProviderList({
    providers,
    enforcement,
    redirectUri,
}: {
    providers: ProviderRow[];
    enforcement: Enforcement;
    redirectUri: string;
}) {
    const [adding, setAdding] = useState(false);
    const [editing, setEditing] = useState<SsoProvider | null>(null);
    const [busy, setBusy] = useState<Record<string, string | null>>({});
    const add = (
        <Button type="button" variant="ghost" icon="add" onClick={() => setAdding(true)}>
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
        <>
            <section aria-labelledby="sign-in-providers" className="space-y-3">
                <SectionHeader
                    id="sign-in-providers"
                    title="Sign-in providers"
                    description="A provider signs you in to the startpage. Full access still asks for a password, code or passkey."
                    actions={providers.length > 0 && add}
                />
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
                            icon: 'sso' as const,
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
                                        router.delete(`/settings/sso-providers/${provider.uuid}`, {
                                            preserveScroll: true,
                                        }),
                                },
                            ],
                        };
                    }}
                    empty={
                        <EmptyState icon="sso" title="Only passwords open the hub">
                            <p>
                                <Link href="/sso" className="text-accent-ink hover:underline">
                                    Single sign-on
                                </Link>{' '}
                                connects the hub to Authentik by itself. Any other OpenID Connect provider is added
                                here.
                            </p>
                            <div className="mt-4">{add}</div>
                        </EmptyState>
                    }
                />

                <Dialog open={adding} onClose={() => setAdding(false)} title="Add provider">
                    <ProviderForm redirectUri={redirectUri} onClose={() => setAdding(false)} />
                </Dialog>
                <DialogFor value={editing}>
                    {(provider) => (
                        <Dialog open onClose={() => setEditing(null)} title={`Edit ${provider.name}`}>
                            <ProviderForm
                                provider={provider}
                                redirectUri={redirectUri}
                                onClose={() => setEditing(null)}
                            />
                        </Dialog>
                    )}
                </DialogFor>
            </section>
            {(providers.length > 0 || enforcement.on) && <PasswordLogins {...enforcement} />}
        </>
    );
}
