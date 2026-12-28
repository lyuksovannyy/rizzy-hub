import { Form, router, usePage } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import Icon from '@/components/ui/Icon';
import { passkeysSupported, unlockWithPasskey } from '@/lib/passkeys';
import {
    clearUnlockRequest,
    finishUnlockRequest,
    localPath,
    requestUnlock,
    useUnlocked,
    useUnlockRequest,
} from '@/lib/unlock';
import { hasUnsealed } from '@/lib/textDraft';
import { hasUnsaved } from '@/lib/unsavedText';
import type { SharedProps } from '@/types';

/**
 * The one way to unlock full access. It opens in place over the current page when something
 * locked is clicked, and on its own over the locked page that stands in for a page asked for
 * while locked, where declining goes Home.
 */
export default function UnlockDialog() {
    const page = usePage<SharedProps>();
    const { unlockMethods, unlockPrompt } = page.props;
    const unlocked = useUnlocked();
    const request = useUnlockRequest();
    const here = localPath(page.url);
    const arrival = page.component === 'Locked' && !unlocked;
    const inPlace = request !== null && request.from === here && !unlocked;
    const open = arrival || inPlace;
    const to = arrival ? here : (request?.to ?? here);

    // A form sent while locked comes back here with a prompt to unlock and try again.
    useEffect(() => {
        if (unlockPrompt && !unlocked && page.component !== 'Locked') {
            requestUnlock();
        }
    }, [unlockPrompt, unlocked, page.component]);

    const decline = () => {
        clearUnlockRequest();
        if (arrival) {
            router.visit('/', { replace: true });
        }
    };

    return (
        <Dialog
            open={open}
            onClose={decline}
            title="Unlock full access"
            description="Everything but the startpage: projects, servers, backups and settings. Locks again after 1 hour idle."
            icon={
                <span
                    aria-hidden
                    className="flex size-9 shrink-0 items-center justify-center rounded-xl border border-privilege/40 bg-privilege/10 text-privilege-ink"
                >
                    <Icon name="lock" />
                </span>
            }
            finalFocus={() => (arrival ? false : request?.trigger?.isConnected ? request.trigger : true)}
        >
            {unlockPrompt && (
                <p
                    role="status"
                    className="rounded-lg border border-privilege/40 bg-privilege/10 px-3 py-2 text-sm text-privilege-ink"
                >
                    {unlockPrompt}
                </p>
            )}
            <UnlockForm
                to={to}
                // A whole new page would lose what somebody typed and could not save.
                reload={arrival && !hasUnsaved() && !hasUnsealed()}
                passkeys={unlockMethods?.passkeys ?? false}
                totp={unlockMethods?.totp ?? false}
                onCancel={decline}
            />
        </Dialog>
    );
}

function UnlockForm({
    to,
    reload,
    passkeys,
    totp,
    onCancel,
}: {
    to: string;
    reload: boolean;
    passkeys: boolean;
    totp: boolean;
    onCancel: () => void;
}) {
    const [method, setMethod] = useState<'password' | 'code'>('password');
    const [switched, setSwitched] = useState(false);
    const [passkeyError, setPasskeyError] = useState<string | null>(null);
    const [passkeyBusy, setPasskeyBusy] = useState(false);

    async function usePasskey() {
        setPasskeyBusy(true);
        setPasskeyError(null);
        try {
            const result = await unlockWithPasskey();
            if (!result.ok) {
                setPasskeyError(result.message ?? 'The passkey was not accepted.');
                setPasskeyBusy(false);
            } else if (reload) {
                window.location.replace(to);
            } else {
                router.visit(to, { preserveScroll: true, preserveState: true, onSuccess: finishUnlockRequest });
            }
        } catch (error) {
            setPasskeyError(error instanceof Error ? error.message : 'The passkey was not accepted.');
            setPasskeyBusy(false);
        }
    }

    return (
        <div className="space-y-4">
            {passkeys && passkeysSupported() && (
                <div className="space-y-2">
                    <Button type="button" icon="unlock" className="w-full" onClick={usePasskey} disabled={passkeyBusy}>
                        Use passkey
                    </Button>
                    {passkeyError && (
                        <p role="alert" className="error">
                            {passkeyError}
                        </p>
                    )}
                    <div className="text-center text-xs text-fg-subtle">or</div>
                </div>
            )}

            <Form
                action="/unlock"
                method="post"
                className="space-y-4"
                transform={(data) => ({ ...data, to, reload })}
                options={{ preserveScroll: true, preserveState: true }}
                onSuccess={finishUnlockRequest}
                resetOnError
            >
                {({ errors, processing }) => (
                    <>
                        {method === 'password' ? (
                            <Field
                                key="password"
                                label="Password"
                                name="password"
                                type="password"
                                autoComplete="current-password"
                                autoFocus={switched}
                                required
                                error={errors.password}
                            />
                        ) : (
                            <Field
                                key="code"
                                label="Authenticator code"
                                name="code"
                                inputMode="numeric"
                                autoComplete="one-time-code"
                                autoFocus={switched}
                                required
                                error={errors.code}
                            />
                        )}
                        <div className="flex flex-wrap items-center gap-2">
                            {totp && (
                                <button
                                    type="button"
                                    className="mr-auto text-xs text-fg-muted hover:text-fg"
                                    onClick={() => {
                                        setSwitched(true);
                                        setMethod(method === 'password' ? 'code' : 'password');
                                    }}
                                >
                                    {method === 'password' ? 'Use an authenticator code' : 'Use your password'}
                                </button>
                            )}
                            <div className="ml-auto flex gap-2">
                                <button type="button" className="btn-ghost" onClick={onCancel}>
                                    Cancel
                                </button>
                                <Button variant={passkeys ? 'ghost' : 'primary'} disabled={processing || passkeyBusy}>
                                    {processing ? 'Unlocking…' : 'Unlock'}
                                </Button>
                            </div>
                        </div>
                    </>
                )}
            </Form>
        </div>
    );
}
