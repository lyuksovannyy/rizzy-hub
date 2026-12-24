import { router } from '@inertiajs/react';
import { useState } from 'react';

import Button from '@/components/ui/Button';
import CopyBlock from '@/components/ui/CopyBlock';
import Reason from '@/components/ui/Reason';
import Status from '@/components/ui/Status';
import { confirm } from '@/lib/confirm';

export interface Enforcement {
    /** Password logins are refused. */
    on: boolean;
    /** The provider this session signed in with, as it is set up now. */
    proven: string | null;
    /** Lets passwords log in again, from the hub's machine. */
    command: string;
    /** Emails of the accounts no provider can sign in. */
    unlinked: string[];
}

const PATH = '/settings/sso-enforcement';

/** Whether a password opens the hub, or only a provider does. */
export default function PasswordLogins({ on, proven, command, unlinked }: Enforcement) {
    const [saving, setSaving] = useState(false);
    const visit = {
        preserveScroll: true,
        onStart: () => setSaving(true),
        onFinish: () => setSaving(false),
    };

    const refuse = async () => {
        const left = unlinked.length > 0 ? ` Not linked, so shut out: ${unlinked.join(', ')}.` : '';
        const question = `Turn off password logins for every account? Only a linked provider signs in then.${left} Sessions that are open now stay open.`;
        if (await confirm(question, { action: 'Turn off' })) router.post(PATH, {}, visit);
    };

    return (
        <section aria-labelledby="password-logins" className="card space-y-3">
            <div className="flex flex-wrap items-center gap-x-4 gap-y-3">
                <div className="min-w-0 flex-1 basis-64 space-y-1">
                    <div className="flex flex-wrap items-center gap-x-3">
                        <h2 id="password-logins" className="text-base font-medium">
                            Password logins
                        </h2>
                        <span className="text-sm">
                            <Status value={on ? 'off' : 'on'} />
                        </span>
                    </div>
                    <p className="max-w-prose text-sm text-fg-muted">
                        {on
                            ? 'Only a linked provider opens the hub. Passwords still unlock full access.'
                            : 'A password opens the hub, and so does a linked provider.'}
                    </p>
                </div>
                {on ? (
                    <Button variant="ghost" type="button" disabled={saving} onClick={() => router.delete(PATH, visit)}>
                        {saving ? 'Turning on…' : 'Turn on password logins'}
                    </Button>
                ) : (
                    <Button
                        variant="ghost"
                        type="button"
                        disabled={saving || proven === null}
                        aria-describedby={proven === null ? 'password-logins-reason' : undefined}
                        onClick={() => void refuse()}
                    >
                        {saving ? 'Turning off…' : 'Turn off password logins'}
                    </Button>
                )}
            </div>
            {!on && proven === null && (
                <Reason id="password-logins-reason">
                    Show first that a provider lets you in: log out, sign in with it, unlock, and come back here.
                    Changing the provider asks for that again.
                </Reason>
            )}
            {on && unlinked.length > 0 && (
                <p className="text-sm text-warning wrap-anywhere">
                    Not linked, so they can&apos;t sign in: {unlinked.join(', ')}
                </p>
            )}
            <div className="space-y-1.5 border-t border-line pt-3">
                <p className="text-sm text-fg-muted">
                    If the provider stops working, run this on the hub&apos;s machine as the user that runs the hub.
                    Passwords log in again at once.
                </p>
                <CopyBlock text={command} />
            </div>
        </section>
    );
}
