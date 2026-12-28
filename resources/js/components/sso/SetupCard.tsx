import { Deferred, Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';
import type { ReactNode } from 'react';

import DialogActions from '@/components/network/DialogActions';
import MachineName from '@/components/servers/MachineName';
import AdminFields from '@/components/sso/AdminFields';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EntityIcon from '@/components/ui/EntityIcon';
import Icon from '@/components/ui/Icon';
import Skeleton from '@/components/ui/Skeleton';
import Status from '@/components/ui/Status';
import { colorClass } from '@/lib/entityIcon';
import { cn } from '@/lib/utils';
import type { AdminDefaults, AuthentikSetup, NextStep, Provider } from '@/types/sso';

export const isSettingUp = (setup: AuthentikSetup) =>
    ['installing', 'creating_admin', 'verifying'].includes(setup.state);

const happening: Partial<Record<AuthentikSetup['state'], string>> = {
    installing: 'Authentik is being installed. Its first start takes a few minutes.',
    creating_admin: 'Making your admin account once Authentik answers.',
    verifying: 'Checking your admin account and deactivating akadmin.',
};

/** One Authentik: how far its setup is, and the one thing that helps when it is stuck. */
export default function SetupCard({
    provider,
    admin,
    nextStep,
    passwordsOff,
}: {
    provider: Provider;
    admin: AdminDefaults;
    nextStep?: NextStep;
    /** Password logins to the hub are turned off. */
    passwordsOff: boolean;
}) {
    const { setup } = provider;

    return (
        <section className="card space-y-4">
            <div className="flex flex-wrap items-center gap-x-4 gap-y-3 pointer-coarse:gap-y-7">
                <EntityIcon icon={provider.icon} color={provider.color} fallback="brand:authentik" size={28} />
                <div className="min-w-0 flex-1 basis-56 space-y-1">
                    {/* Two links one above the other: the upper one is hit from above, the lower one from below. */}
                    <h2 className="tap-links text-base font-medium [--tap-down:-0.25rem] [--tap-up:-1rem]">
                        <Link
                            href={`/services/${provider.uuid}`}
                            className={cn('break-words hover:underline', provider.color && colorClass[provider.color])}
                        >
                            {provider.name}
                        </Link>
                    </h2>
                    <p className="tap-links flex flex-wrap items-center gap-x-2 text-xs text-fg-muted [--tap-down:-1.75rem] [--tap-up:0px]">
                        <Status value={provider.status} />
                        <span className="inline-flex max-w-full gap-1.5">
                            <span className="shrink-0">on</span>
                            <MachineName server={provider.server} />
                        </span>
                    </p>
                </div>
                <span className="inline-flex items-center gap-2 text-xs text-fg-muted">
                    Setup <Status value={setup.state} variant="badge" />
                </span>
                {provider.url && (
                    <Button
                        type="button"
                        variant="ghost"
                        icon="link"
                        onClick={() => window.open(provider.url!, '_blank', 'noreferrer')}
                    >
                        Open Authentik
                    </Button>
                )}
            </div>

            {isSettingUp(setup) && (
                <p className="text-sm text-fg-muted" role="status">
                    {happening[setup.state]} Nothing is connected until this ends; then the hub, your apps and their
                    domains are, by themselves.
                </p>
            )}
            {setup.state === 'ready' && <LeftToYou provider={provider} passwordsOff={passwordsOff} />}
            {setup.state === 'incomplete' && (
                <Unready
                    title="The setup is incomplete"
                    reason={setup.failure}
                    connected="Apps and domains connected before keep working."
                >
                    <Deferred
                        data="next_steps"
                        fallback={
                            <div className="space-y-2" role="status" aria-label="Asking Authentik who uses it">
                                <Skeleton className="h-4 w-64 max-w-full" />
                                <Skeleton className="h-9 w-32" />
                            </div>
                        }
                    >
                        <Next provider={provider} admin={admin} next={nextStep} />
                    </Deferred>
                </Unready>
            )}
            {setup.state === 'suspended' && (
                <Unready
                    title="Authentik is no longer as the hub set it up"
                    reason={setup.failure}
                    connected="Apps and domains connected before may not be able to sign in through it."
                >
                    <p className="max-w-prose text-sm text-fg-muted">
                        If its database was replaced, restore a backup taken after its setup. If there is none, start
                        over:
                    </p>
                    <StartOver provider={provider} />
                </Unready>
            )}
        </section>
    );
}

/** What the hub doesn't do by itself, once everything else is done. */
function LeftToYou({ provider, passwordsOff }: { provider: Provider; passwordsOff: boolean }) {
    const key = `rizzy:left-to-you:${provider.uuid}`;
    const [read, setRead] = useState(() => {
        try {
            return window.localStorage.getItem(key) !== null;
        } catch {
            return false;
        }
    });
    if (read) return null;

    const dismiss = () => {
        setRead(true);
        // The button goes with the notes.
        document.getElementById('main')?.focus({ preventScroll: true });
        try {
            window.localStorage.setItem(key, 'read');
        } catch {
            // Private windows and full storage: they come back on the next visit.
        }
    };

    return (
        <div className="space-y-2 border-t border-line pt-4 text-sm">
            <div className="flex items-center justify-between gap-3">
                <h3 className="font-medium">Left to you</h3>
                <Button type="button" variant="ghost" size="sm" onClick={dismiss}>
                    Dismiss
                </Button>
            </div>
            <ul className="max-w-prose list-disc space-y-1.5 pl-5 text-fg-muted marker:text-fg-subtle">
                <li>
                    <span className="text-fg">Let others in.</span> Each new connection gets a group in Authentik that
                    holds only{' '}
                    {provider.setup.admin_username ? (
                        <span className="font-mono wrap-anywhere">{provider.setup.admin_username}</span>
                    ) : (
                        'your admin'
                    )}{' '}
                    at first. Open the group to add people.
                </li>
                <li>
                    <span className="text-fg">Decide about passwords.</span>{' '}
                    {passwordsOff
                        ? 'Password logins to the hub are off. Allow them again in '
                        : 'Password logins to the hub stay on until you turn them off in '}
                    <Link href="/settings/accounts" className="text-accent-ink hover:underline">
                        Settings, Accounts and sign-in
                    </Link>
                    .
                </li>
            </ul>
        </div>
    );
}

/** Why nothing can be connected, and below it the one thing that helps. */
function Unready({
    title,
    reason,
    connected,
    children,
}: {
    title: string;
    reason: string | null;
    connected: string;
    children: ReactNode;
}) {
    return (
        <div className="space-y-3 border-t border-line pt-4">
            <div className="max-w-prose space-y-1 text-sm">
                <h3 className="flex items-center gap-2 font-medium">
                    <Icon name="warning" size={16} className="shrink-0 text-warning" />
                    {title}
                </h3>
                {reason && <p className="break-words">{reason}</p>}
                <p className="text-fg-muted">Nothing new can be connected to it. {connected}</p>
            </div>
            {children}
        </div>
    );
}

function Next({ provider, admin, next }: { provider: Provider; admin: AdminDefaults; next?: NextStep }) {
    const [finishing, setFinishing] = useState(false);

    if (next?.step === 'finish') {
        return (
            <>
                <p className="max-w-prose text-sm text-fg-muted">
                    Nobody but its built-in akadmin has an account in it yet, so the hub can still make your admin. That
                    finishes the setup, deactivates akadmin and connects everything in the list below.
                </p>
                <Button type="button" onClick={() => setFinishing(true)}>
                    Finish setup
                </Button>
                <FinishDialog provider={provider} admin={admin} open={finishing} onClose={() => setFinishing(false)} />
            </>
        );
    }
    if (next?.step === 'done') {
        return (
            <>
                <p className="max-w-prose text-sm text-fg-muted">
                    Its setup was finished before, as Authentik itself remembers, and your admin account is still there.
                    The hub had forgotten it and knows it again now. Nothing was changed in Authentik.
                </p>
                <Button type="button" onClick={() => router.reload()}>
                    Continue
                </Button>
            </>
        );
    }
    if (next?.step === 'start_over') {
        return (
            <>
                <p className="max-w-prose text-sm text-fg-muted">
                    People already have accounts in it, or its setup was finished before and that admin is gone, so the
                    hub can&apos;t make its admin any more. The only way to a complete setup is to start over:
                </p>
                <StartOver provider={provider} />
            </>
        );
    }

    return (
        <>
            <p className="max-w-prose text-sm text-fg-muted">
                The hub couldn&apos;t check whether the setup can still be finished.{' '}
                {next?.step === 'unknown' && next.reason}
            </p>
            <Button type="button" variant="ghost" onClick={() => router.reload({ only: ['next_steps'] })}>
                Check again
            </Button>
        </>
    );
}

function StartOver({ provider }: { provider: Provider }) {
    return (
        <ol className="max-w-prose list-decimal space-y-1 pl-5 text-sm text-fg-muted marker:text-fg-subtle">
            <li>
                Back up {provider.name} on{' '}
                <Link href={`/services/${provider.uuid}`} className="text-accent-ink hover:underline">
                    its service page
                </Link>{' '}
                if you need anything from it. Its accounts don&apos;t move to the new one.
            </li>
            {provider.dependents.length > 0 && (
                <li className="break-words">Disconnect what signs in through it: {provider.dependents.join(', ')}.</li>
            )}
            <li>Remove the service together with its volumes.</li>
            <li>Come back here and set up Authentik again.</li>
        </ol>
    );
}

function FinishDialog({
    provider,
    admin,
    open,
    onClose,
}: {
    provider: Provider;
    admin: AdminDefaults;
    open: boolean;
    onClose: () => void;
}) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Finish the setup"
            description={`The hub makes this admin in ${provider.name}, checks it and deactivates the built-in akadmin. It can't add or reset an admin later.`}
        >
            <Form
                action={`/sso/${provider.uuid}`}
                method="put"
                options={{ preserveScroll: true }}
                onSuccess={onClose}
                className="space-y-4"
            >
                {({ errors, processing }) => (
                    <>
                        <AdminFields admin={admin} errors={errors} />
                        <DialogActions
                            onClose={onClose}
                            processing={processing}
                            label="Finish setup"
                            busyLabel="Finishing…"
                        />
                    </>
                )}
            </Form>
        </Dialog>
    );
}
