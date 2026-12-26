import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import CopyBlock from '@/components/ui/CopyBlock';
import Reason from '@/components/ui/Reason';

export interface SsoProvider {
    uuid: string;
    name: string;
    issuer: string;
    client_id: string;
    scopes: string;
    button_label: string | null;
    enabled: boolean;
    /** Set while password logins are off and rest on this provider. */
    required_since: string | null;
}

/** Adds a provider, or edits the one given. The hub reads its discovery document before saving a new address. */
export default function ProviderForm({
    provider,
    redirectUri,
    onClose,
}: {
    provider?: SsoProvider;
    redirectUri: string;
    onClose: () => void;
}) {
    return (
        <Form
            action={provider ? `/settings/sso-providers/${provider.uuid}` : '/settings/sso-providers'}
            method={provider ? 'put' : 'post'}
            onSuccess={onClose}
            options={{ preserveScroll: true }}
            className="space-y-3"
        >
            {({ errors, processing }) => (
                <>
                    {provider?.required_since && (
                        <Reason>
                            Password logins are off and rest on this provider, so only its name and button label can
                            change.
                        </Reason>
                    )}
                    <div>
                        <p className="label">Redirect URI</p>
                        <CopyBlock text={redirectUri} />
                        <p className="mt-1 text-xs text-fg-muted">
                            Register the hub at the provider as a confidential client with exactly this address and an
                            RSA, EC or Ed25519 signing key.
                        </p>
                    </div>
                    <Field
                        label="Name"
                        name="name"
                        data-autofocus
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
                        label={provider ? 'Client secret (leave empty to keep it)' : 'Client secret'}
                        name="client_secret"
                        type="password"
                        autoComplete="off"
                        error={errors.client_secret}
                    />
                    {/* What is refused in here must not stay folded away. */}
                    <details open={errors.scopes || errors.button_label ? true : undefined}>
                        <summary className="tap cursor-pointer text-sm font-medium">Advanced</summary>
                        <div className="mt-3 space-y-3">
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
                        </div>
                    </details>
                    {provider && (
                        <div>
                            <label className="flex items-center gap-2 text-sm">
                                <Checkbox name="enabled" value="1" defaultChecked={provider.enabled} />
                                Offer it on the login page
                            </label>
                            {errors.enabled && (
                                <p role="alert" className="error">
                                    {errors.enabled}
                                </p>
                            )}
                        </div>
                    )}
                    <div className="flex justify-end gap-2">
                        <Button type="button" variant="ghost" onClick={onClose}>
                            Cancel
                        </Button>
                        <Button disabled={processing}>
                            {processing ? 'Checking…' : provider ? 'Save provider' : 'Add provider'}
                        </Button>
                    </div>
                </>
            )}
        </Form>
    );
}
