import { Form, Link, router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import Field from '@/components/Field';
import StatusDot, { statusLabel } from '@/components/StatusDot';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import Icon, { BrandIcon } from '@/components/ui/Icon';
import Menu, { MenuItem } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';

interface Install {
    uuid: string;
    name: string;
    status: string;
    project: string;
    server: string | null;
    url: string | null;
    admin: string | null;
}

interface Client extends Install {
    kind: string;
    linked: string | null;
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

export default function SsoShow({
    providers,
    clients,
    missing,
    hosts,
    proxies,
    admin,
}: {
    providers: Install[];
    clients: Client[];
    missing: { key: string; name: string }[];
    hosts: Host[];
    proxies: ProxyOption[];
    admin: { name: string; username: string; email: string };
}) {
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
                    <section className="space-y-3">
                        {providers.map((provider) => (
                            <div key={provider.uuid} className="card flex flex-wrap items-center gap-x-4 gap-y-2 p-5">
                                <BrandIcon name="authentik" size={28} />
                                <div className="min-w-0 flex-1">
                                    <Link
                                        href={`/services/${provider.uuid}`}
                                        className="font-medium break-words hover:text-accent-ink"
                                    >
                                        {provider.name}
                                    </Link>
                                    <p className="flex flex-wrap items-center gap-x-2 text-xs text-fg-subtle">
                                        <StatusDot status={provider.status} />
                                        {statusLabel(provider.status)} · {provider.server ?? 'this machine'}
                                        {provider.admin && <> · admin {provider.admin}</>}
                                    </p>
                                </div>
                                {provider.url && (
                                    <Button
                                        variant="ghost"
                                        icon="link"
                                        onClick={() => window.open(provider.url!, '_blank', 'noreferrer')}
                                    >
                                        Open Authentik
                                    </Button>
                                )}
                            </div>
                        ))}
                    </section>

                    {providers
                        .filter((provider) => !provider.admin)
                        .map((provider) => (
                            <AdminForm key={provider.uuid} provider={provider} admin={admin} />
                        ))}

                    <section className="space-y-3">
                        <div>
                            <h2 className="font-medium">Connections</h2>
                            <p className="text-sm text-fg-muted">
                                A connected app shows &quot;Sign in with Authentik&quot;, and Authentik admins are
                                admins there too.
                            </p>
                        </div>
                        <ul className="card divide-y divide-line p-0">
                            {clients.map((client) => (
                                <ClientRow key={client.uuid} client={client} providers={providers} />
                            ))}
                            {missing.map((app) => (
                                <li key={app.key} className="flex flex-wrap items-center gap-3 px-5 py-4">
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
                </>
            )}
        </AppLayout>
    );
}

function ClientRow({ client, providers }: { client: Client; providers: Install[] }) {
    const through = providers.find((provider) => provider.uuid === client.linked);
    const connect = (authentik: string) => router.post(`/services/${client.uuid}/sign-in`, { authentik });

    return (
        <li className="flex flex-wrap items-center gap-x-3 gap-y-2 px-5 py-4">
            <BrandIcon name={client.kind.toLowerCase()} />
            <div className="min-w-0 flex-1">
                <Link href={`/services/${client.uuid}`} className="font-medium break-words hover:text-accent-ink">
                    {client.name}
                </Link>
                <p className="text-xs text-fg-subtle">
                    {client.kind} · {client.server ?? 'this machine'} · in {client.project}
                </p>
            </div>
            {through ? (
                <>
                    <span className="flex items-center gap-1 text-sm text-success">
                        <Icon name="check" size={14} />
                        Connected{providers.length > 1 && ` to ${through.name}`}
                    </span>
                    <Button variant="ghost" onClick={() => router.delete(`/services/${client.uuid}/sign-in`)}>
                        Disconnect
                    </Button>
                </>
            ) : providers.length === 1 ? (
                <Button variant="ghost" icon="sso" onClick={() => connect(providers[0].uuid)}>
                    Connect
                </Button>
            ) : (
                <Menu label={`Connect ${client.name}`} trigger={<span className="text-sm">Connect to…</span>}>
                    {(close) =>
                        providers.map((provider) => (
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

function SetupForm({
    hosts,
    proxies,
    admin,
}: {
    hosts: Host[];
    proxies: ProxyOption[];
    admin: { name: string; username: string; email: string };
}) {
    const [ready, setReady] = useState(false);
    const usable = hosts.filter((host) => !host.reason);

    if (usable.length === 0) {
        return (
            <EmptyState icon="sso" title="No machine can run Authentik yet">
                Join a server to the WireGuard network first.
            </EmptyState>
        );
    }

    return (
        <Form action="/sso" method="post" className="card max-w-2xl space-y-6 p-6">
            {({ errors, processing }) => (
                <>
                    <div className="flex items-start gap-3">
                        <BrandIcon name="authentik" size={28} />
                        <div>
                            <h2 className="font-medium">Set up Authentik</h2>
                            <p className="text-sm text-fg-muted">
                                Installs Authentik and makes you its admin. Connect Grafana and Forgejo afterwards.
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

                    <AdminFields admin={admin} errors={errors} onReady={setReady} />

                    <div className="flex justify-end">
                        <Button
                            icon="sso"
                            disabled={processing}
                            reason={ready ? null : 'Pick a password of 8+ characters and type it twice.'}
                        >
                            Set up single sign-on
                        </Button>
                    </div>
                </>
            )}
        </Form>
    );
}

type Admin = { name: string; username: string; email: string };

/** The admin account typed for Authentik, with live password checks. */
function AdminFields({
    admin,
    errors,
    onReady,
}: {
    admin: Admin;
    errors: Record<string, string>;
    onReady: (ready: boolean) => void;
}) {
    const [password, setPassword] = useState('');
    const [confirmation, setConfirmation] = useState('');
    const checks = [
        { ok: password.length >= 8, label: 'At least 8 characters' },
        { ok: password.length >= 12 || /[^a-zA-Z0-9]/.test(password), label: '12+ characters or a symbol' },
        { ok: password !== '' && password === confirmation, label: 'Both passwords match' },
    ];
    const ready = checks[0].ok && checks[2].ok;
    useEffect(() => onReady(ready), [ready, onReady]);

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

/** For an Authentik installed before the hub asked for an admin: only akadmin could sign in. */
function AdminForm({ provider, admin }: { provider: Install; admin: Admin }) {
    const [ready, setReady] = useState(false);

    return (
        <Form
            action={`/sso/${provider.uuid}/admin`}
            method="post"
            className="card max-w-2xl space-y-4 p-6"
            options={{ preserveScroll: true }}
            resetOnSuccess
        >
            {({ errors, processing }) => (
                <>
                    <div>
                        <h2 className="font-medium">No admin account in {provider.name} yet</h2>
                        <p className="text-sm text-fg-muted">
                            It was installed without one, so only its recovery account akadmin can sign in. Add yours
                            and sign in with it everywhere Authentik is connected.
                        </p>
                    </div>
                    <AdminFields admin={admin} errors={errors} onReady={setReady} />
                    <div className="flex justify-end">
                        <Button
                            icon="sso"
                            disabled={processing}
                            reason={ready ? null : 'Pick a password of 8+ characters and type it twice.'}
                        >
                            Add admin account
                        </Button>
                    </div>
                </>
            )}
        </Form>
    );
}
