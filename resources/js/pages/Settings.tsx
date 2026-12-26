import { Form, router } from '@inertiajs/react';
import { useState } from 'react';

import ConfirmForm from '@/components/ConfirmForm';
import Field from '@/components/Field';
import PasskeyList from '@/components/settings/PasskeyList';
import type { Passkey } from '@/components/settings/PasskeyList';
import SessionList from '@/components/settings/SessionList';
import type { OpenSession } from '@/components/settings/SessionList';
import SettingsTabs from '@/components/SettingsTabs';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import Menu, { MenuItem } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import Status from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import { confirm } from '@/lib/confirm';
import { useLast } from '@/lib/last';

interface Props {
    uuid: string;
    sessions: OpenSession[] | null;
    passkeys: Passkey[];
    hasTotp: boolean;
    pendingTotp: { secret: string; url: string; qr: string } | null;
    searchUrl: string;
}

export default function Settings({ uuid, sessions, passkeys, hasTotp, pendingTotp, searchUrl }: Props) {
    const [changing, setChanging] = useState(false);
    const [addingCodes, setAddingCodes] = useState(false);
    const close = () => setChanging(false);
    const deleteAccount = async () => {
        const question =
            'Delete your own account? Your startpage, passkeys and linked logins are lost, and you are signed out everywhere. Projects and servers stay.';
        if (await confirm(question, { action: 'Delete' })) router.delete(`/settings/accounts/${uuid}`);
    };

    return (
        <AppLayout title="Your account">
            <PageHeader
                icon="settings"
                title="Your account"
                description="Your password, authenticator codes, passkeys and sessions."
                actions={
                    <Menu label="Account actions">
                        {() => (
                            <MenuItem icon="delete" danger onSelect={() => void deleteAccount()}>
                                Delete account
                            </MenuItem>
                        )}
                    </Menu>
                }
            />
            <SettingsTabs />

            <div className="grid items-start gap-6 md:grid-cols-2">
                <section className="card space-y-3">
                    <h2 className="text-base font-medium">Password</h2>
                    <p className="text-sm text-fg-muted">
                        Logs you in and always unlocks full access. The hub can&apos;t reset it if you forget it.
                    </p>
                    <Button variant="ghost" type="button" onClick={() => setChanging(true)}>
                        Change password
                    </Button>
                </section>

                <section className="card space-y-3">
                    <div className="flex flex-wrap items-center gap-x-3">
                        <h2 className="text-base font-medium">Authenticator codes</h2>
                        <span className="text-sm">
                            <Status value={hasTotp ? 'on' : 'off'} />
                        </span>
                    </div>
                    {hasTotp ? (
                        <>
                            <p className="text-sm text-fg-muted">You can unlock with a 6-digit code from your app.</p>
                            <ConfirmForm
                                action="/settings/totp"
                                method="delete"
                                options={{ preserveScroll: true }}
                                question="Turn off authenticator codes? The codes in your app stop unlocking the hub."
                                confirmLabel="Turn off"
                            >
                                <Button variant="ghost">Turn off codes</Button>
                            </ConfirmForm>
                        </>
                    ) : (
                        <>
                            <p className="text-sm text-fg-muted">
                                Unlock with a 6-digit code from an app on your phone instead of your password.
                            </p>
                            <Button variant="ghost" type="button" onClick={() => setAddingCodes(true)}>
                                Turn on codes
                            </Button>
                        </>
                    )}
                </section>
            </div>

            <TotpDialog totp={pendingTotp} open={addingCodes} onClose={() => setAddingCodes(false)} />
            <PasskeyList passkeys={passkeys} />
            <SessionList sessions={sessions} />

            <section className="card space-y-3">
                <h2 className="text-base font-medium">Search</h2>
                <Form
                    action="/settings"
                    method="put"
                    options={{ preserveScroll: true }}
                    className="max-w-prose space-y-3"
                >
                    {({ errors, processing }) => (
                        <>
                            <Field
                                label="Search URL ({query} is replaced)"
                                name="search_url"
                                defaultValue={searchUrl}
                                error={errors.search_url}
                            />
                            <Button variant="ghost" disabled={processing}>
                                {processing ? 'Saving…' : 'Save search URL'}
                            </Button>
                        </>
                    )}
                </Form>
            </section>

            <Dialog
                open={changing}
                onClose={close}
                title="Change password"
                description="Signs you out everywhere else."
            >
                <Form
                    action="/settings/password"
                    method="put"
                    onSuccess={close}
                    options={{ preserveScroll: true }}
                    resetOnError={['current_password']}
                    className="space-y-3"
                >
                    {({ errors, processing }) => (
                        <>
                            <Field
                                label="Current password"
                                name="current_password"
                                type="password"
                                autoComplete="current-password"
                                error={errors.current_password}
                            />
                            <Field
                                label="New password"
                                name="password"
                                type="password"
                                autoComplete="new-password"
                                error={errors.password}
                            />
                            <Field
                                label="Repeat new password"
                                name="password_confirmation"
                                type="password"
                                autoComplete="new-password"
                                error={errors.password_confirmation}
                            />
                            <div className="flex justify-end gap-2">
                                <Button type="button" variant="ghost" onClick={close}>
                                    Cancel
                                </Button>
                                <Button disabled={processing}>{processing ? 'Changing…' : 'Change password'}</Button>
                            </div>
                        </>
                    )}
                </Form>
            </Dialog>
        </AppLayout>
    );
}

type Totp = NonNullable<Props['pendingTotp']>;

/** The code to scan is a secret, so it is on screen only while codes are being turned on. */
function TotpDialog({ totp, open, onClose }: { totp: Totp | null; open: boolean; onClose: () => void }) {
    const shown = useLast(totp);

    return (
        <Dialog
            open={open && totp !== null}
            onClose={onClose}
            title="Turn on authenticator codes"
            description="Scan this in your authenticator app, then enter the code it shows."
        >
            {shown && (
                <Form
                    action="/settings/totp"
                    method="post"
                    options={{ preserveScroll: true }}
                    onSuccess={onClose}
                    className="space-y-3"
                >
                    {({ errors, processing }) => (
                        <>
                            {shown.qr && (
                                <img
                                    src={`data:image/png;base64,${shown.qr}`}
                                    alt="QR code for the authenticator app"
                                    className="size-40 rounded-lg bg-white p-2"
                                />
                            )}
                            <p className="text-xs text-fg-muted">
                                Or type this key into it: <code className="break-all">{shown.secret}</code>
                            </p>
                            <Field
                                label="Code"
                                name="code"
                                inputMode="numeric"
                                placeholder="123456"
                                autoComplete="one-time-code"
                                error={errors.code}
                            />
                            <div className="flex justify-end gap-2">
                                <Button type="button" variant="ghost" onClick={onClose}>
                                    Cancel
                                </Button>
                                <Button disabled={processing}>{processing ? 'Turning on…' : 'Turn on codes'}</Button>
                            </div>
                        </>
                    )}
                </Form>
            )}
        </Dialog>
    );
}
