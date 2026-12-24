import { Form, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import SettingsTabs from '@/components/SettingsTabs';
import { Checkbox } from '@/components/ui/base/checkbox';
import Badge from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import CopyBlock from '@/components/ui/CopyBlock';
import Dialog from '@/components/ui/Dialog';
import PageHeader from '@/components/ui/PageHeader';
import Pagination, { usePagination } from '@/components/ui/Pagination';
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
    const [editing, setEditing] = useState<SsoProvider | null>(null);
    const page = usePagination(providers, 'sso-providers');

    return (
        <AppLayout title="Sign-in">
            <PageHeader icon="settings" title="Settings" />
            <SettingsTabs />
            <div className="grid gap-6 xl:grid-cols-[2fr_1fr]">
                <div className="space-y-3">
                    <p className="text-sm text-fg-muted">
                        Sign in to the hub with an OpenID Connect provider. It opens the startpage only: full access
                        still asks for your password, a code or a passkey. A login works only after its account is
                        linked here.
                    </p>
                    {providers.length === 0 && (
                        <p className="text-sm text-fg-subtle">No provider yet. Password login is the only way in.</p>
                    )}
                    {page.items.map((row) => (
                        <ProviderCard key={row.provider.uuid} {...row} onEdit={() => setEditing(row.provider)} />
                    ))}
                    <Pagination state={page} label="Sign-in providers" />
                </div>

                <section className="card space-y-3 self-start">
                    <h2 className="font-medium">Add a provider</h2>
                    <div className="space-y-1">
                        <p className="text-sm text-fg-muted">
                            Register the hub there as a confidential client with this exact redirect URI:
                        </p>
                        <CopyBlock text={redirect_uri} />
                    </div>
                    <ProviderForm action="/settings/sso-providers" method="post" submit="Add provider" />
                </section>
            </div>

            <Dialog
                open={editing !== null}
                onClose={() => setEditing(null)}
                title={editing ? `Edit ${editing.name}` : 'Edit'}
            >
                {editing && (
                    <ProviderForm
                        action={`/settings/sso-providers/${editing.uuid}`}
                        method="put"
                        submit="Save"
                        provider={editing}
                        onSuccess={() => setEditing(null)}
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
                <h2 className="font-medium">{provider.name}</h2>
                <Badge tone={provider.enabled ? 'success' : 'neutral'}>{provider.enabled ? 'On' : 'Off'}</Badge>
                <span className="min-w-0 text-xs break-all text-fg-subtle">{provider.issuer}</span>
                <div className="ml-auto flex gap-3">
                    <button className="tap text-xs text-fg-subtle hover:text-fg" onClick={onEdit}>
                        Edit
                    </button>
                    <button className="tap text-xs text-fg-subtle hover:text-danger" onClick={() => void remove()}>
                        Remove
                    </button>
                </div>
            </div>
            <div className="flex flex-wrap items-center gap-3 border-t border-line pt-3 text-sm">
                {identity ? (
                    <>
                        <span>
                            Linked to you{identity.email && <> as {identity.email}</>}
                            <span className="ml-2 text-xs text-fg-subtle">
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
    provider,
    onSuccess,
}: {
    action: string;
    method: 'post' | 'put';
    submit: string;
    provider?: SsoProvider;
    onSuccess?: () => void;
}) {
    return (
        <Form
            action={action}
            method={method}
            resetOnSuccess
            onSuccess={onSuccess}
            options={{ preserveScroll: true }}
            className="space-y-3"
        >
            {({ errors, processing }) => (
                <>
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
                        label="Scopes"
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
                    <Button className="w-full" disabled={processing}>
                        {processing ? 'Checking…' : submit}
                    </Button>
                </>
            )}
        </Form>
    );
}
