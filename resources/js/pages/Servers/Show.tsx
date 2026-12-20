import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import StatusDot, { ServerStatus } from '@/components/StatusDot';
import Button from '@/components/ui/Button';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import type { CheckStatus, Preflight, Server } from '@/types';
import { confirm } from '@/lib/confirm';
import Time from '@/components/ui/Time';
import CopyBlock from '@/components/ui/CopyBlock';

interface ServerProxy {
    uuid: string;
    status: string;
}

const badge: Record<CheckStatus, string> = {
    ok: 'bg-success/10 text-success border-success/40',
    warn: 'bg-warning/10 text-warning border-warning/40',
    fail: 'bg-danger/10 text-danger border-danger/40',
};

export default function ServerShow({
    server,
    preflight,
    gateway,
    bootstrap,
    bootstrapScript,
    proxy,
    restorable,
}: {
    server: Server;
    preflight: Preflight | null;
    gateway: Server | null;
    bootstrap: string;
    bootstrapScript: string;
    proxy: ServerProxy | null;
    restorable: string[];
}) {
    const [busy, setBusy] = useState(false);
    const authorizedKeys = `mkdir -p ~/.ssh && echo '${server.public_key}' >> ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys`;
    const run = (path: string) =>
        router.post(
            path,
            {},
            {
                onStart: () => setBusy(true),
                onFinish: () => setBusy(false),
                preserveScroll: true,
            },
        );
    const needsSetup = preflight?.checks.some(
        (c) => c.status !== 'ok' && ['linger', 'socket', 'restart', 'quadlet'].includes(c.key),
    );

    const noGateway = 'Choose a gateway below first.';

    return (
        <AppLayout title={server.name}>
            <PageHeader
                back={{ href: '/servers', label: 'Servers' }}
                icon="servers"
                title={server.name}
                description={
                    <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
                        <span className="font-mono text-accent-ink">{server.wg_address}</span>
                        <span className="break-all">
                            {server.username}@{server.host}:{server.port}
                        </span>
                    </span>
                }
                actions={<ServerStatus status={server.status} />}
            />

            <section className="card space-y-2">
                <h2 className="font-medium">1. Let the hub in</h2>
                <p className="text-sm text-fg-muted">
                    Run this once on the server, logged in as <code>{server.username}</code>. It authorizes this
                    hub&apos;s own key for that user only.
                </p>
                <CopyBlock text={authorizedKeys} />
                {server.local && (
                    <>
                        <p className="text-sm text-fg-muted">
                            This is the machine the hub runs on. The hub still talks to it over SSH, at{' '}
                            <code>{server.host}</code>, because from inside its container it can&apos;t reach the
                            host&apos;s systemd or root any other way. If no SSH server runs here yet, start one once
                            (root; on Debian and Ubuntu the unit is <code>ssh</code>):
                        </p>
                        <CopyBlock text="sudo systemctl enable --now sshd" />
                        <p className="text-xs text-fg-subtle">
                            That opens port 22 on your network too. Key-only login (PasswordAuthentication no) is enough
                            for most home setups. If Check server can&apos;t connect, set the real address below to this
                            machine&apos;s LAN IP.
                        </p>
                    </>
                )}
            </section>

            <section className="card space-y-3">
                <div className="flex items-center gap-2">
                    <h2 className="font-medium">2. Auto setup</h2>
                    <div className="ml-auto flex gap-2">
                        <button
                            className="btn-ghost"
                            disabled={busy}
                            onClick={() => run(`/servers/${server.uuid}/checks`)}
                        >
                            {busy ? 'Working…' : 'Check server'}
                        </button>
                        {needsSetup && (
                            <button
                                className="btn"
                                disabled={busy}
                                onClick={() => run(`/servers/${server.uuid}/setups`)}
                            >
                                Set up
                            </button>
                        )}
                    </div>
                </div>
                <p className="text-sm text-fg-muted">
                    {server.runtime === 'docker'
                        ? 'The check is read-only. The hub drives Docker as this user and never installs packages, touches sshd or firewalls, or uses sudo; anything that needs root shows the exact command for you to run.'
                        : 'The check is read-only. Set up only enables the Podman socket, restart on boot, lingering and the Quadlet folder for this user. It never installs packages, touches sshd or firewalls, or uses sudo; anything that needs root shows the exact command for you to run.'}
                </p>
                {preflight ? (
                    <div className="space-y-2">
                        <div className="text-xs text-fg-subtle">
                            {preflight.hostname} · {preflight.os_id} · {preflight.user} (uid {preflight.uid}) · checked{' '}
                            <Time value={server.checked_at} />
                        </div>
                        {preflight.checks.map((check) => (
                            <div key={check.key} className="flex flex-wrap items-start gap-3 text-sm">
                                <span
                                    className={`w-14 rounded border px-2 py-0.5 text-center text-xs uppercase ${badge[check.status]}`}
                                >
                                    {check.status}
                                </span>
                                <span className="w-20 font-medium">{check.key}</span>
                                <span className="text-fg-muted">{check.detail}</span>
                                {check.hint && (
                                    <code className="basis-full pl-36 text-xs text-warning">{check.hint}</code>
                                )}
                            </div>
                        ))}
                    </div>
                ) : (
                    <p className="text-sm text-fg-subtle">Not checked yet.</p>
                )}
            </section>

            <section className="card space-y-3">
                <div className="flex items-center gap-2">
                    <h2 className="font-medium">3. WireGuard</h2>
                    <Button
                        className="ml-auto"
                        disabled={busy}
                        reason={gateway ? null : noGateway}
                        onClick={() => run(`/servers/${server.uuid}/wireguard`)}
                    >
                        {busy ? 'Working…' : 'Connect WireGuard'}
                    </Button>
                </div>
                <p className="text-sm text-fg-muted">
                    This server&apos;s permanent network address is{' '}
                    <code className="text-accent-ink">{server.wg_address}</code>. Point apps at it, never at the real
                    address.{' '}
                    {gateway
                        ? server.wg_gateway
                            ? `This is the gateway: every other server dials ${gateway.wg_endpoint ?? gateway.host} on UDP 51820 unless the endpoint says otherwise.`
                            : `It dials the gateway, ${gateway.name}.`
                        : 'Choose a gateway below before connecting.'}
                </p>
                <p className="text-sm text-fg-muted">
                    WireGuard needs root once. Connect installs it itself if <code>{server.username}</code> has
                    passwordless sudo; otherwise run this once on the server, then click Connect again:
                </p>
                <CopyBlock text={bootstrap} />
                <details className="text-sm text-fg-muted">
                    <summary className="cursor-pointer">What that script does as root</summary>
                    <p className="mt-2">
                        It installs wireguard-tools, then a helper at /usr/local/sbin/rizzy-wg, and a sudoers rule that
                        lets {server.username} run that helper and nothing else as root. The helper only writes
                        /etc/wireguard/rizzy.conf and restarts that one interface, and refuses any config line that
                        could run a command. On the gateway it also turns on IP forwarding and adds two iptables rules
                        for its UDP port and for traffic between servers.
                    </p>
                    <pre className="mt-2 max-h-96 overflow-auto rounded-lg border border-line bg-code p-3 font-mono text-xs text-fg">
                        {bootstrapScript}
                    </pre>
                </details>

                <Form
                    action={`/servers/${server.uuid}/gateway`}
                    method="put"
                    className="flex flex-wrap items-end gap-2 border-t border-line pt-3"
                >
                    {({ errors, processing }) => (
                        <>
                            <div className="min-w-64 flex-1">
                                <Field
                                    label="Public endpoint, if not the address above"
                                    name="endpoint"
                                    defaultValue={server.wg_endpoint ?? ''}
                                    placeholder={`${server.host}:51820`}
                                    error={errors.endpoint}
                                />
                            </div>
                            <button className="btn-ghost" disabled={processing}>
                                {server.wg_gateway ? 'Save endpoint' : 'Make this the gateway'}
                            </button>
                        </>
                    )}
                </Form>
                <p className="text-xs text-fg-subtle">
                    The gateway is the one machine with an open UDP port, such as a VPS or a home server behind a
                    forwarded port. For a VPS, also allow UDP 51820 in the provider&apos;s firewall (Oracle: the
                    subnet&apos;s security list). After changing the gateway, use Sync network on the Servers page.
                </p>
            </section>

            {proxy && (
                <div className="card flex items-center gap-3 text-sm">
                    <StatusDot status={proxy.status} />
                    <span>This machine runs the reverse proxy.</span>
                    <Link href="/proxies" className="tap ml-auto text-accent-ink hover:underline">
                        Manage it on the Proxy page
                    </Link>
                </div>
            )}

            <Form
                action={`/servers/${server.uuid}`}
                method="put"
                className="card grid gap-2 sm:grid-cols-[1fr_1fr_8rem_6rem_8rem_auto] sm:items-end"
            >
                {({ errors, processing }) => (
                    <>
                        <Field
                            label="Name"
                            name="name"
                            defaultValue={server.name}
                            maxLength={100}
                            error={errors.name}
                        />
                        <Field label="Real address" name="host" defaultValue={server.host} error={errors.host} />
                        <Field
                            label="SSH user"
                            name="username"
                            defaultValue={server.username}
                            error={errors.username}
                        />
                        <Field label="Port" name="port" type="number" defaultValue={server.port} error={errors.port} />
                        <label className="block">
                            <span className="label">Runtime</span>
                            <select
                                name="runtime"
                                className="input"
                                defaultValue={server.runtime}
                                disabled={server.local}
                            >
                                <option value="podman">Podman</option>
                                <option value="docker">Docker</option>
                            </select>
                            {errors.runtime && <p className="error">{errors.runtime}</p>}
                        </label>
                        <button className="btn-ghost" disabled={processing}>
                            Save
                        </button>
                        <p className="text-xs text-fg-subtle sm:col-span-6">
                            Replacing the machine? Change the real address here. The WireGuard address and keys stay, so
                            nothing that talks to {server.wg_address} changes; authorize the hub&apos;s key on the new
                            machine, check it, and connect WireGuard again.
                        </p>
                    </>
                )}
            </Form>

            {restorable.length > 0 && (
                <section className="card space-y-2">
                    <div className="flex items-center gap-2">
                        <h2 className="font-medium">Restore after replacing the machine</h2>
                        <button
                            className="btn-ghost ml-auto"
                            disabled={busy}
                            onClick={() =>
                                void confirm(
                                    `Restore the newest backup of ${restorable.join(', ')} onto ${server.name}? Their current volumes there are overwritten.`,
                                ).then((yes) => yes && run(`/servers/${server.uuid}/restores`))
                            }
                        >
                            Restore all
                        </button>
                    </div>
                    <p className="text-sm text-fg-muted">
                        Once the new machine is checked and on WireGuard, this restores the newest backup of{' '}
                        {restorable.join(', ')} and deploys them again.
                    </p>
                </section>
            )}

            <div className="flex gap-2">
                <Link href={`/servers/${server.uuid}/terminal`} className="btn-ghost">
                    Terminal
                </Link>
                <Link href={`/containers?server=${server.uuid}`} className="btn-ghost">
                    Containers on {server.name}
                </Link>
                <button
                    className="btn-danger ml-auto"
                    onClick={() =>
                        void confirm(`Remove ${server.name}, its keys and its WireGuard interface?`).then(
                            (yes) => yes && router.delete(`/servers/${server.uuid}`),
                        )
                    }
                >
                    Remove server
                </button>
            </div>
        </AppLayout>
    );
}
