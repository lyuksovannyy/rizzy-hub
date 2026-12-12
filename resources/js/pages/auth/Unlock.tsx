import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import AuthLayout from '@/layouts/AuthLayout';
import { passkeysSupported, unlockWithPasskey } from '@/lib/passkeys';

interface Props {
    hasPasskeys: boolean;
    hasTotp: boolean;
}

export default function Unlock({ hasPasskeys, hasTotp }: Props) {
    const [method, setMethod] = useState<'password' | 'code'>('password');
    const [passkeyError, setPasskeyError] = useState<string | null>(null);
    const [busy, setBusy] = useState(false);

    async function usePasskey() {
        setBusy(true);
        setPasskeyError(null);
        try {
            const result = await unlockWithPasskey();
            if (result.ok) {
                router.visit(result.redirect ?? '/');
            } else {
                setPasskeyError(result.message ?? 'The passkey was not accepted.');
            }
        } catch (error) {
            setPasskeyError(error instanceof Error ? error.message : 'The passkey was not accepted.');
        } finally {
            setBusy(false);
        }
    }

    return (
        <AuthLayout
            title="Unlock full access"
            subtitle="Containers, servers, AI and settings. Locks again after 1 hour idle."
        >
            {hasPasskeys && passkeysSupported() && (
                <div className="space-y-2">
                    <button type="button" className="btn w-full" onClick={usePasskey} disabled={busy}>
                        Use passkey
                    </button>
                    {passkeyError && <p className="error">{passkeyError}</p>}
                    <div className="text-center text-xs text-zinc-500">or</div>
                </div>
            )}

            <Form action="/unlock" method="post" className="space-y-3" resetOnError>
                {({ errors, processing }) => (
                    <>
                        {method === 'password' ? (
                            <Field
                                label="Password"
                                name="password"
                                type="password"
                                autoComplete="current-password"
                                autoFocus
                                error={errors.password}
                            />
                        ) : (
                            <Field
                                label="Authenticator code"
                                name="code"
                                inputMode="numeric"
                                autoComplete="one-time-code"
                                autoFocus
                                error={errors.code}
                            />
                        )}
                        <button className={hasPasskeys ? 'btn-ghost w-full' : 'btn w-full'} disabled={processing}>
                            Unlock
                        </button>
                    </>
                )}
            </Form>

            <div className="flex justify-between text-xs text-zinc-500">
                {hasTotp ? (
                    <button
                        type="button"
                        className="hover:text-white"
                        onClick={() => setMethod(method === 'password' ? 'code' : 'password')}
                    >
                        {method === 'password' ? 'Use an authenticator code' : 'Use your password'}
                    </button>
                ) : (
                    <span />
                )}
                <Link href="/" className="hover:text-white">
                    Back to start
                </Link>
            </div>
        </AuthLayout>
    );
}
