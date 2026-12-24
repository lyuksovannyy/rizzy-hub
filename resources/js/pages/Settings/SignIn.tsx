import { Form, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import SettingsTabs from '@/components/SettingsTabs';
import { Checkbox } from '@/components/ui/base/checkbox';
import Badge from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import CopyBlock from '@/components/ui/CopyBlock';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import PageHeader from '@/components/ui/PageHeader';
import Time from '@/components/ui/Time';
import AppLayout from '@/layouts/AppLayout';
import { confirm } from '@/lib/confirm';

interface SsoProvider {
    uuid: string;
    name: string;
    issuer: string;
    client_id: string;
    scopes: string;
    button_label: string | null;
    enabled: boolean;
}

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

export default function SignIn({ providers, redirect_uri }: { providers: ProviderRow[]; redirect_uri: string }) {
    const [adding, setAdding] = useState(false);
    const [editing, setEditing] = useState<SsoProvider | null>(null);
    const add = (
        <Button type="button" onClick={() => setAdding(true)}>
            Add provider
        </Button>
    );

    return (
        <AppLayout title="Sign-in">
            <PageHeader icon="settings" title="Settings" actions={providers.length > 0 && add} />
            <SettingsTabs />
            {providers.length === 0 ? (
                <EmptyState icon="sso" title="Only passwords open the hub">
                    <p>
                        Add an OpenID Connect provider, such as Authentik, and link your account to sign in with it.
                        Full access still asks for your password, a code or a passkey.
                    </p>
                    <div className="mt-4">{add}</div>
                </EmptyState>
            ) : (
                <>
                    <p className="max-w-prose text-sm text-fg-muted">
                        A provider opens the startpage only: full access still asks for your password, a code or a
                        passkey. A login works once its account is linked here.
                    </p>
                    {providers.map((row) => (
                        <ProviderCard key={row.provider.uuid} {...row} onEdit={() => setEditing(row.provider)} />
                    ))}
                </>
            )}

            <Dialog open={adding} onClose={() => setAdding(false)} title="Add provider">
                <ProviderForm
                    action="/settings/sso-providers"
                    method="post"
                    submit="Add provider"
                    redirectUri={redirect_uri}
                    onClose={() => setAdding(false)}
                />
            </Dialog>
            <Dialog
                open={editing !== null}
                onClose={() => setEditing(null)}
                title={editing ? `Edit ${editing.name}` : 'Edit provider'}
            >
                {editing && (
                    <ProviderForm
                        action={`/settings/sso-providers/${editing.uuid}`}
                        method="put"
                        submit="Save provider"
                        redirectUri={redirect_uri}
                        provider={editing}
                        onClose={() => setEditing(null)}
                    />
                )}
            </Dialog>
        </AppLayout>
    );
}

function ProviderCard({ provider, accounts, identity, onEdit }: ProviderRow & { onEdit: () => void }) {
    const [leaving, setLeaving] = useState(false);

    const link = () =>
        router.post(
            `/settings/sso-providers/${provider.uuid}/identities`,
            {},
            { onStart: () => setLeaving(true), onFinish: () => setLeaving(false) },
        );
    const unlink = async () => {
        const question = `Unlink your ${provider.name} account? Signing in with it stops working.`;
        if (identity && (await confirm(question, { action: 'Unlink' }))) {
            router.delete(`/settings/sso-identities/${identity.uuid}`, { preserveScroll: true });
        }
    };
    const remove = async () => {
        const links = accounts === 1 ? '1 linked account loses' : `${accounts} linked accounts lose`;
        const question =
            accounts === 0
                ? `Remove ${provider.name}?`
                : `Remove ${provider.name}? ${links} this way to sign in. Passwords keep working.`;
        if (await confirm(question, { action: 'Remove' })) {
            router.delete(`/settings/sso-providers/${provider.uuid}`, { preserveScroll: true });
        }
    };

    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                <h2 className="text-base font-medium">{provider.name}</h2>
                <Badge tone={provider.enabled ? 'success' : 'neutral'}>{provider.enabled ? 'On' : 'Off'}</Badge>
                <span className="min-w-0 font-mono text-xs break-all text-fg-muted">{provider.issuer}</span>
                <div className="ml-auto flex gap-3">
                    <button className="tap text-xs text-fg-muted hover:text-fg" onClick={onEdit}>
                        Edit
                    </button>
                    <button className="tap text-xs text-fg-muted hover:text-danger" onClick={() => void remove()}>
                        Remove
                    </button>
                </div>
            </div>
            <div className="flex flex-wrap items-center gap-3 border-t border-line pt-3 text-sm">
                {identity ? (
                    <>
                        <span>
                            Linked to you{identity.email && <> as {identity.email}</>}
                            <span className="ml-2 text-xs text-fg-muted">
                                {identity.last_used_at ? (
                                    <>
                                        used <Time value={identity.last_used_at} />
                                    </>
                                ) : (
                                    'never used'
                                )}
                            </span>
                        </span>
                        <Button variant="ghost" size="sm" className="ml-auto" onClick={() => void unlink()}>
                            Unlink
                        </Button>
                    </>
                ) : (
                    <>
                        <span className="text-fg-muted">Your account isn&apos;t linked.</span>
                        <Button
                            size="sm"
                            className="ml-auto"
                            onClick={link}
                            disabled={leaving}
                            reason={provider.enabled ? null : 'Turn the provider on first.'}
                        >
                            Link this provider
                        </Button>
                    </>
                )}
            </div>
        </section>
    );
}

function ProviderForm({
    action,
    method,
    submit,
    redirectUri,
    provider,
    onClose,
}: {
    action: string;
    method: 'post' | 'put';
    submit: string;
    redirectUri: string;
    provider?: SsoProvider;
    onClose: () => void;
}) {
    return (
        <Form
            action={action}
            method={method}
            onSuccess={onClose}
            options={{ preserveScroll: true }}
            className="space-y-3"
        >
            {({ errors, processing }) => (
                <>
                    <div>
                        <p className="label">Redirect URI</p>
                        <CopyBlock text={redirectUri} />
                        <p className="mt-1 text-xs text-fg-muted">
                            Register the hub at the provider as a confidential client with exactly this address.
                        </p>
                    </div>
                    <Field
                        label="Name"
                        name="name"
                        placeholder="Authentik"
                        maxLength={100}
                        defaultValue={provider?.name}
                        error={errors.name}
                    />
                    <Field
                        label="Issuer"
                        name="issuer"
                        type="url"
                        placeholder="https://auth.example.com/application/o/hub/"
                        defaultValue={provider?.issuer}
                        error={errors.issuer}
                    />
                    <Field
                        label="Client ID"
                        name="client_id"
                        autoComplete="off"
                        defaultValue={provider?.client_id}
                        error={errors.client_id}
                    />
                    <Field
                        label="Client secret"
                        name="client_secret"
                        type="password"
                        autoComplete="off"
                        placeholder={provider ? 'Leave empty to keep the stored secret' : undefined}
                        error={errors.client_secret}
                    />
                    <Field
                        label="Scopes (optional)"
                        name="scopes"
                        defaultValue={provider?.scopes ?? 'openid email'}
                        error={errors.scopes}
                    />
                    <Field
                        label="Button label (optional)"
                        name="button_label"
                        placeholder="Continue with Authentik"
                        maxLength={60}
                        defaultValue={provider?.button_label ?? ''}
                        error={errors.button_label}
                    />
                    {provider && (
                        <label className="flex items-center gap-2 text-sm text-fg-muted">
                            <Checkbox name="enabled" value="1" defaultChecked={provider.enabled} />
                            Offer it on the login page
                        </label>
                    )}
                    <div className="flex justify-end gap-2">
                        <Button type="button" variant="ghost" onClick={onClose}>
                            Cancel
                        </Button>
                        <Button disabled={processing}>{processing ? 'Checking…' : submit}</Button>
                    </div>
                </>
            )}
        </Form>
    );
}
