import { Form, Link } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import SettingsTabs from '@/components/SettingsTabs';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import { passkeysSupported, registerPasskey } from '@/lib/passkeys';
import { router } from '@inertiajs/react';
import Time from '@/components/ui/Time';
import Pagination, { usePagination } from '@/components/ui/Pagination';

interface Props {
    accounts: { id: number; name: string; email: string }[];
    passkeys: { uuid: string; name: string; last_used_at: string | null; created_at: string }[];
    hasTotp: boolean;
    pendingTotp: { secret: string; url: string; qr: string } | null;
    searchUrl: string;
}

export default function Settings({ accounts, passkeys, hasTotp, pendingTotp, searchUrl }: Props) {
    const [passkeyName, setPasskeyName] = useState('');
    const [passkeyError, setPasskeyError] = useState<string | null>(null);
    const passkeyPage = usePagination(passkeys, 'passkeys');
    const accountPage = usePagination(accounts, 'accounts');

    async function addPasskey() {
        setPasskeyError(null);
        try {
            const result = await registerPasskey(passkeyName || 'Passkey');
            if (result.ok) {
                setPasskeyName('');
                router.reload();
            } else {
                setPasskeyError(result.message ?? 'The passkey was not saved.');
            }
        } catch (error) {
            setPasskeyError(error instanceof Error ? error.message : 'The passkey was not saved.');
        }
    }

    return (
        <AppLayout title="Settings">
            <PageHeader icon="settings" title="Settings" />
            <SettingsTabs />
            <div className="grid gap-6 md:grid-cols-2">
                <section className="card space-y-3">
                    <h2 className="font-medium">Passkeys</h2>
                    <p className="text-sm text-fg-muted">
                        The fastest way to unlock. Needs HTTPS or localhost, and APP_URL set to the address you use.
                    </p>
                    {passkeyPage.items.map((passkey) => (
                        <div key={passkey.uuid} className="flex items-center gap-2 text-sm">
                            <span>{passkey.name}</span>
                            <span className="text-xs text-fg-subtle">
                                {passkey.last_used_at ? (
                                    <>
                                        used <Time value={passkey.last_used_at} />
                                    </>
                                ) : (
                                    'never used'
                                )}
                            </span>
                            <Link
                                href={`/passkeys/${passkey.uuid}`}
                                method="delete"
                                as="button"
                                className="tap ml-auto text-xs text-danger"
                            >
                                remove
                            </Link>
                        </div>
                    ))}
                    <Pagination state={passkeyPage} label="Passkeys" />
                    {passkeysSupported() ? (
                        <div className="flex gap-2">
                            <input
                                className="input"
                                placeholder="Name, e.g. MacBook"
                                value={passkeyName}
                                onChange={(e) => setPasskeyName(e.target.value)}
                            />
                            <button className="btn" onClick={addPasskey}>
                                Add
                            </button>
                        </div>
                    ) : (
                        <p className="text-xs text-warning">
                            This browser or address can&apos;t use passkeys (it must be HTTPS or localhost).
                        </p>
                    )}
                    {passkeyError && <p className="error">{passkeyError}</p>}
                </section>

                <section className="card space-y-3">
                    <h2 className="font-medium">Authenticator codes</h2>
                    {hasTotp ? (
                        <div className="flex items-center justify-between text-sm">
                            <span className="text-accent-ink">On. You can unlock with a 6-digit code.</span>
                            <Link href="/settings/totp" method="delete" as="button" className="btn-danger">
                                Turn off
                            </Link>
                        </div>
                    ) : (
                        pendingTotp && (
                            <Form action="/settings/totp" method="post" className="space-y-3">
                                {({ errors, processing }) => (
                                    <>
                                        <p className="text-sm text-fg-muted">
                                            Scan this in your authenticator app, then enter the code it shows.
                                        </p>
                                        {pendingTotp.qr && (
                                            <img
                                                src={`data:image/png;base64,${pendingTotp.qr}`}
                                                alt="TOTP QR code"
                                                className="h-40 w-40 rounded bg-white p-2"
                                            />
                                        )}
                                        <code className="block text-xs break-all text-fg-subtle">
                                            {pendingTotp.secret}
                                        </code>
                                        <div className="flex gap-2">
                                            <input
                                                name="code"
                                                className="input"
                                                inputMode="numeric"
                                                placeholder="123456"
                                                autoComplete="one-time-code"
                                            />
                                            <button className="btn" disabled={processing}>
                                                Turn on
                                            </button>
                                        </div>
                                        {errors.code && <p className="error">{errors.code}</p>}
                                    </>
                                )}
                            </Form>
                        )
                    )}
                </section>

                <section className="card space-y-3">
                    <h2 className="font-medium">Accounts</h2>
                    <p className="text-sm text-fg-muted">
                        Every account is a full workspace with the same access, including servers. Only create one for
                        someone you would hand root to.
                    </p>
                    {accountPage.items.map((account) => (
                        <div key={account.id} className="text-sm">
                            {account.name} <span className="text-fg-subtle">{account.email}</span>
                        </div>
                    ))}
                    <Pagination state={accountPage} label="Accounts" />
                    <Form
                        action="/accounts"
                        method="post"
                        resetOnSuccess
                        className="space-y-2 border-t border-line pt-3"
                    >
                        {({ errors, processing }) => (
                            <>
                                <Field label="Name" name="name" error={errors.name} />
                                <Field label="Email" name="email" type="email" error={errors.email} />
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
                                />
                                <button className="btn" disabled={processing}>
                                    Create account
                                </button>
                            </>
                        )}
                    </Form>
                </section>

                <section className="card space-y-3">
                    <h2 className="font-medium">Search</h2>
                    <Form action="/settings" method="put" className="space-y-2">
                        {({ errors, processing }) => (
                            <>
                                <Field
                                    label="Search URL ({query} is replaced)"
                                    name="search_url"
                                    defaultValue={searchUrl}
                                    error={errors.search_url}
                                />
                                <button className="btn" disabled={processing}>
                                    Save
                                </button>
                            </>
                        )}
                    </Form>
                </section>
            </div>
        </AppLayout>
    );
}
