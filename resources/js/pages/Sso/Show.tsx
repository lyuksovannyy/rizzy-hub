import { Deferred, Form, Link, router, usePoll } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import Icon, { BrandIcon } from '@/components/ui/Icon';
import Menu, { MenuItem } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import Reason from '@/components/ui/Reason';
import Skeleton from '@/components/ui/Skeleton';
import Status from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import { confirm } from '@/lib/confirm';
import { reloadUnattended } from '@/lib/unlock';

interface Install {
    uuid: string;
    name: string;
    status: string;
    project: string;
    server: string | null;
    url: string | null;
}

interface Setup {
    state: 'installing' | 'creating_admin' | 'verifying' | 'ready' | 'incomplete' | 'suspended';
    admin_username: string | null;
    failure: string | null;
}

interface Provider extends Install {
    setup: Setup;
    /** Apps and domains that sign in through it. */
    dependents: string[];
}

/** What an incomplete setup allows; asked of Authentik itself, so it arrives after the page. */
type NextStep = { step: 'finish' } | { step: 'done' } | { step: 'start_over' } | { step: 'unknown'; reason: string };

interface Client extends Install {
    kind: string;
    linked: string | null;
    /** Still set up for an Authentik that is gone. */
    stranded: boolean;
}

interface Host {
    key: string;
    name: string;
    reason: string | null;
}

interface ProxyOption {
    uuid: string;
    server: string;
}

type Admin = { name: string; username: string; email: string };

const isRunning = (setup: Setup) => ['installing', 'creating_admin', 'verifying'].includes(setup.state);

export default function SsoShow({
    providers,
    clients,
    missing,
    hosts,
    proxies,
    admin,
    next_steps,
}: {
    providers: Provider[];
    clients: Client[];
    missing: { key: string; name: string }[];
    hosts: Host[];
    proxies: ProxyOption[];
    admin: Admin;
    next_steps?: Record<string, NextStep>;
}) {
    const running = providers.some((provider) => isRunning(provider.setup));
    const { start, stop } = usePoll(3000, { only: ['providers'] }, { autoStart: false });
    const wasRunning = useRef(running);

    useEffect(() => {
        if (running) start();
        else stop();
        // Whatever it ended as, the next step and the apps' buttons depend on it.
        if (wasRunning.current && !running) reloadUnattended();
        wasRunning.current = running;
    }, [running, start, stop]);

    return (
        <AppLayout title="Single sign-on">
            <PageHeader
                icon="sso"
                title="Single sign-on"
                description="One account for your apps, through Authentik. Connected apps send their login to it."
            />

            {providers.length === 0 ? (
                <SetupForm hosts={hosts} proxies={proxies} admin={admin} />
            ) : (
                <>
                    {providers.map((provider) => (
                        <ProviderCard
                            key={provider.uuid}
                            provider={provider}
                            admin={admin}
                            nextStep={next_steps?.[provider.uuid]}
                        />
                    ))}
                    <Connections clients={clients} missing={missing} providers={providers} />
                </>
            )}
        </AppLayout>
    );
}

function ProviderCard({ provider, admin, nextStep }: { provider: Provider; admin: Admin; nextStep?: NextStep }) {
    const { setup } = provider;

    return (
        <section className="card space-y-4">
            <div className="flex flex-wrap items-center gap-x-4 gap-y-3">
                <BrandIcon name="authentik" size={28} />
                <div className="min-w-0 flex-1 basis-56 space-y-1">
                    <h2 className="text-base font-medium">
                        <Link href={`/services/${provider.uuid}`} className="break-words hover:text-accent-ink">
                            {provider.name}
                        </Link>
                    </h2>
                    <p className="flex flex-wrap items-center gap-x-2 text-xs text-fg-muted">
                        <Status value={provider.status} />
                        <span>on {provider.server ?? 'this machine'}</span>
                        {setup.state === 'ready' && setup.admin_username && (
                            <span>
                                · admin <span className="font-mono">{setup.admin_username}</span>
                            </span>
                        )}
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

            {isRunning(setup) && (
                <p className="text-sm text-fg-muted" role="status">
                    {setup.state === 'installing'
                        ? 'Authentik is being installed. Its first start takes a few minutes.'
                        : setup.state === 'creating_admin'
                          ? 'Making your admin account once Authentik answers.'
                          : 'Checking your admin account and deactivating akadmin.'}{' '}
                    Nothing can be connected until this ends.
                </p>
            )}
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

function Next({ provider, admin, next }: { provider: Provider; admin: Admin; next?: NextStep }) {
    const [finishing, setFinishing] = useState(false);

    if (next?.step === 'finish') {
        return (
            <>
                <p className="max-w-prose text-sm text-fg-muted">
                    Nobody but its built-in akadmin has an account in it yet, so the hub can still make your admin. That
                    finishes the setup and deactivates akadmin.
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
                    hub can't make its admin any more. The only way to a complete setup is to start over:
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
    admin: Admin;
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
                        <div className="flex justify-end gap-2">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button disabled={processing}>{processing ? 'Finishing…' : 'Finish setup'}</Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}

function Connections({
    clients,
    missing,
    providers,
}: {
    clients: Client[];
    missing: { key: string; name: string }[];
    providers: Provider[];
}) {
    const ready = providers.filter((provider) => provider.setup.state === 'ready');

    return (
        <section className="space-y-3">
            <div className="space-y-1">
                <h2 className="text-base font-medium">Connections</h2>
                <p className="max-w-prose text-sm text-fg-muted">
                    A connected app shows &quot;Sign in with Authentik&quot;, and Authentik admins are admins there too.
                </p>
                {ready.length === 0 && <Reason>Apps can be connected once Authentik&apos;s setup is ready.</Reason>}
            </div>
            <ul className="card divide-y divide-line p-0">
                {clients.map((client) => (
                    <ClientRow key={client.uuid} client={client} providers={providers} ready={ready} />
                ))}
                {missing.map((app) => (
                    <li key={app.key} className="flex flex-wrap items-center gap-3 p-4">
                        <BrandIcon name={app.key} className="opacity-60 grayscale" />
                        <span className="min-w-0 flex-1 text-sm text-fg-muted">
                            {app.name} isn&apos;t installed yet.
                        </span>
                        <Button variant="ghost" href={`/apps/${app.key}`}>
                            Install {app.name}
                        </Button>
                    </li>
                ))}
            </ul>
        </section>
    );
}

function ClientRow({ client, providers, ready }: { client: Client; providers: Provider[]; ready: Provider[] }) {
    const through = providers.find((provider) => provider.uuid === client.linked);
    const connect = (authentik: string) =>
        router.post(`/services/${client.uuid}/sign-in`, { authentik }, { preserveScroll: true });
    const disconnect = async () => {
        const again =
            !through || through.setup.state === 'ready'
                ? ''
                : ` You can't connect it again until ${through.name}'s setup is ready.`;
        if (
            await confirm(`Disconnect ${client.name}? It goes back to its own login.${again}`, { action: 'Disconnect' })
        ) {
            router.delete(`/services/${client.uuid}/sign-in`, { preserveScroll: true });
        }
    };

    return (
        <li className="flex flex-wrap items-center gap-x-3 gap-y-2 p-4">
            <BrandIcon name={client.kind.toLowerCase()} />
            <div className="min-w-0 flex-1">
                <Link href={`/services/${client.uuid}`} className="font-medium break-words hover:text-accent-ink">
                    {client.name}
                </Link>
                <p className="text-xs text-fg-subtle">
                    {client.kind} · {client.server ?? 'this machine'} · in {client.project}
                </p>
                {client.stranded && (
                    <Reason>The Authentik it signed in through is gone. Connect it again or disconnect it.</Reason>
                )}
            </div>
            {client.stranded && (
                <Button type="button" variant="ghost" onClick={() => void disconnect()}>
                    Disconnect
                </Button>
            )}
            {through ? (
                <>
                    <span className="flex items-center gap-1 text-sm text-success">
                        <Icon name="check" size={14} />
                        Connected{providers.length > 1 && ` to ${through.name}`}
                    </span>
                    <Button type="button" variant="ghost" onClick={() => void disconnect()}>
                        Disconnect
                    </Button>
                </>
            ) : ready.length <= 1 ? (
                <Button
                    type="button"
                    variant="ghost"
                    icon="sso"
                    disabled={ready.length === 0}
                    onClick={() => connect(ready[0].uuid)}
                >
                    Connect
                </Button>
            ) : (
                <Menu label={`Connect ${client.name}`} trigger={<span className="text-sm">Connect to…</span>}>
                    {(close) =>
                        ready.map((provider) => (
                            <MenuItem
                                key={provider.uuid}
                                onSelect={() => {
                                    close();
                                    connect(provider.uuid);
                                }}
                            >
                                {provider.name}
                            </MenuItem>
                        ))
                    }
                </Menu>
            )}
        </li>
    );
}

function SetupForm({ hosts, proxies, admin }: { hosts: Host[]; proxies: ProxyOption[]; admin: Admin }) {
    const usable = hosts.filter((host) => !host.reason);

    if (usable.length === 0) {
        return (
            <EmptyState icon="sso" title="No machine can run Authentik yet">
                Join a server to the WireGuard network first.
            </EmptyState>
        );
    }

    return (
        <Form action="/sso" method="post" className="card max-w-2xl space-y-6">
            {({ errors, processing }) => (
                <>
                    <div className="flex items-start gap-3">
                        <BrandIcon name="authentik" size={28} />
                        <div>
                            <h2 className="text-base font-medium">Set up Authentik</h2>
                            <p className="text-sm text-fg-muted">
                                Installs Authentik, makes this account its admin, checks it and deactivates the built-in
                                akadmin. The hub can&apos;t add or reset an admin later, so keep the password.
                            </p>
                        </div>
                    </div>

                    <fieldset className="space-y-3">
                        <legend className="text-sm font-medium">Where it runs</legend>
                        <div className="grid gap-3 sm:grid-cols-2">
                            <label className="block">
                                <span className="label">Machine</span>
                                <select name="server" className="input" defaultValue={usable[0].key}>
                                    {hosts.map((host) => (
                                        <option key={host.key} value={host.key} disabled={!!host.reason}>
                                            {host.reason ? `${host.name} (${host.reason})` : host.name}
                                        </option>
                                    ))}
                                </select>
                                {errors.server && <p className="error">{errors.server}</p>}
                            </label>
                            {proxies.length > 0 && (
                                <Field
                                    label="Domain (recommended)"
                                    name="hostname"
                                    placeholder="auth.example.com"
                                    error={errors.hostname}
                                />
                            )}
                        </div>
                        {proxies.length > 1 && (
                            <label className="block">
                                <span className="label">Proxy</span>
                                <select name="proxy" className="input">
                                    {proxies.map((proxy) => (
                                        <option key={proxy.uuid} value={proxy.uuid}>
                                            {proxy.server}
                                        </option>
                                    ))}
                                </select>
                            </label>
                        )}
                        {proxies.length === 1 && <input type="hidden" name="proxy" value={proxies[0].uuid} />}
                        {errors.proxy && <p className="error">{errors.proxy}</p>}
                        <p className="text-xs text-fg-subtle">
                            Apps send your browser to Authentik&apos;s address, so it must open from everywhere you use
                            them. A domain does that.
                        </p>
                    </fieldset>

                    <AdminFields admin={admin} errors={errors} />

                    <div className="flex justify-end">
                        <Button icon="sso" disabled={processing}>
                            {processing ? 'Setting up…' : 'Set up Authentik'}
                        </Button>
                    </div>
                </>
            )}
        </Form>
    );
}

/** The admin account typed for Authentik, with live password checks. */
function AdminFields({ admin, errors }: { admin: Admin; errors: Record<string, string> }) {
    const [password, setPassword] = useState('');
    const [confirmation, setConfirmation] = useState('');
    const checks = [
        { ok: password.length >= 8, label: 'At least 8 characters' },
        { ok: password.length >= 12 || /[^a-zA-Z0-9]/.test(password), label: '12+ characters or a symbol' },
        { ok: password !== '' && password === confirmation, label: 'Both passwords match' },
    ];

    return (
        <fieldset className="space-y-3">
            <legend className="text-sm font-medium">Your admin account in Authentik</legend>
            <div className="grid gap-3 sm:grid-cols-2">
                <Field label="Name" name="name" defaultValue={admin.name} maxLength={150} error={errors.name} />
                <Field
                    label="Username"
                    name="username"
                    defaultValue={admin.username}
                    maxLength={150}
                    autoComplete="off"
                    error={errors.username}
                />
            </div>
            <Field label="Email" name="email" type="email" defaultValue={admin.email} error={errors.email} />
            <div className="grid gap-3 sm:grid-cols-2">
                <Field
                    label="Password"
                    name="password"
                    type="password"
                    autoComplete="new-password"
                    value={password}
                    onChange={(event) => setPassword(event.target.value)}
                    error={errors.password}
                />
                <Field
                    label="Confirm password"
                    name="password_confirmation"
                    type="password"
                    autoComplete="new-password"
                    value={confirmation}
                    onChange={(event) => setConfirmation(event.target.value)}
                />
            </div>
            <ul className="flex flex-wrap gap-x-4 gap-y-1 text-xs" aria-live="polite">
                {checks.map((check) => (
                    <li
                        key={check.label}
                        className={`flex items-center gap-1 transition-colors duration-[var(--motion-fast)] ${check.ok ? 'text-success' : 'text-fg-subtle'}`}
                    >
                        <Icon name={check.ok ? 'check' : 'close'} size={12} />
                        {check.label}
                    </li>
                ))}
            </ul>
        </fieldset>
    );
}
