import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import StatusDot from '@/components/StatusDot';
import AppLayout from '@/layouts/AppLayout';
import type { CheckStatus, Preflight, Server } from '@/types';

interface ServerProxy {
    uuid: string;
    acme_email: string | null;
    lan_address: string | null;
    dns: boolean;
    dns_upstream: string;
    status: string;
    status_detail: string | null;
    synced_at: string | null;
}

interface OutsideRoute {
    uuid: string;
    hostname: string;
    protocol: 'http' | 'tcp' | 'udp';
    scope: 'public' | 'lan';
    target_host: string;
    target_https: boolean;
    port: number;
    public_port: number;
}

const badge: Record<CheckStatus, string> = {
    ok: 'bg-emerald-950 text-emerald-300 border-emerald-800',
    warn: 'bg-amber-950 text-amber-300 border-amber-800',
    fail: 'bg-red-950 text-red-300 border-red-800',
};

export default function ServerShow({
    server,
    preflight,
    gateway,
    bootstrap,
    bootstrapScript,
    proxy,
    outsideRoutes,
    publicAddress,
    restorable,
}: {
    server: Server;
    preflight: Preflight | null;
    gateway: Server | null;
    bootstrap: string;
    bootstrapScript: string;
    proxy: ServerProxy | null;
    outsideRoutes: OutsideRoute[];
    publicAddress: string | null;
    restorable: string[];
}) {
    const [busy, setBusy] = useState(false);
    const authorizedKeys = `mkdir -p ~/.ssh && echo '${server.public_key}' >> ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys`;
    const run = (path: string) =>
        router.post(path, {}, { onStart: () => setBusy(true), onFinish: () => setBusy(false), preserveScroll: true });
    const needsSetup = preflight?.checks.some(
        (c) => c.status !== 'ok' && ['linger', 'socket', 'restart', 'quadlet'].includes(c.key),
    );

    return (
        <AppLayout title={server.name}>
            <div className="flex items-center gap-3">
                <Link href="/servers" className="text-sm text-zinc-400 hover:text-white">
                    ← Servers
                </Link>
                <h1 className="text-xl font-semibold">{server.name}</h1>
                <span className="font-mono text-sm text-emerald-300">{server.wg_address}</span>
                <span className="text-sm text-zinc-500">
                    {server.username}@{server.host}:{server.port}
                </span>
                <span className="ml-auto text-xs text-zinc-500">{server.status}</span>
            </div>

            <section className="card space-y-2">
                <h2 className="font-medium">1. Let the hub in</h2>
                <p className="text-sm text-zinc-400">
                    Run this once on the server, logged in as <code>{server.username}</code>. It authorizes this
                    hub&apos;s own key for that user only.
                </p>
                <pre className="overflow-x-auto rounded-lg bg-black p-3 font-mono text-xs text-zinc-300 select-all">
                    {authorizedKeys}
                </pre>
                {server.local && (
                    <>
                        <p className="text-sm text-zinc-400">
                            This is the machine the hub runs on. The hub still talks to it over SSH, at{' '}
                            <code>{server.host}</code>, because from inside its container it can&apos;t reach the
                            host&apos;s systemd or root any other way. If no SSH server runs here yet, start one once
                            (root; on Debian and Ubuntu the unit is <code>ssh</code>):
                        </p>
                        <pre className="overflow-x-auto rounded-lg bg-black p-3 font-mono text-xs text-zinc-300 select-all">
                            sudo systemctl enable --now sshd
                        </pre>
                        <p className="text-xs text-zinc-500">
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
                <p className="text-sm text-zinc-400">
                    The check is read-only. Set up only enables the Podman socket, restart on boot, lingering and the
                    Quadlet folder for this user. It never installs packages, touches sshd or firewalls, or uses sudo;
                    anything that needs root shows the exact command for you to run.
                </p>
                {preflight ? (
                    <div className="space-y-2">
                        <div className="text-xs text-zinc-500">
                            {preflight.hostname} · {preflight.os_id} · {preflight.user} (uid {preflight.uid}) · checked{' '}
                            {server.checked_at}
                        </div>
                        {preflight.checks.map((check) => (
                            <div key={check.key} className="flex flex-wrap items-start gap-3 text-sm">
                                <span
                                    className={`w-14 rounded border px-2 py-0.5 text-center text-xs uppercase ${badge[check.status]}`}
                                >
                                    {check.status}
                                </span>
                                <span className="w-20 font-medium">{check.key}</span>
                                <span className="text-zinc-400">{check.detail}</span>
                                {check.hint && (
                                    <code className="basis-full pl-36 text-xs text-amber-300">{check.hint}</code>
                                )}
                            </div>
                        ))}
                    </div>
                ) : (
                    <p className="text-sm text-zinc-500">Not checked yet.</p>
                )}
            </section>

            <section className="card space-y-3">
                <div className="flex items-center gap-2">
                    <h2 className="font-medium">3. WireGuard</h2>
                    <button
                        className="btn ml-auto"
                        disabled={busy || !gateway}
                        onClick={() => run(`/servers/${server.uuid}/wireguard`)}
                    >
                        {busy ? 'Working…' : 'Connect WireGuard'}
                    </button>
                </div>
                <p className="text-sm text-zinc-400">
                    This server&apos;s permanent network address is{' '}
                    <code className="text-emerald-300">{server.wg_address}</code>. Point apps at it, never at the real
                    address.{' '}
                    {gateway
                        ? server.wg_gateway
                            ? `This is the gateway: every other server dials ${gateway.wg_endpoint ?? gateway.host} on UDP 51820 unless the endpoint says otherwise.`
                            : `It dials the gateway, ${gateway.name}.`
                        : 'Choose a gateway below before connecting.'}
                </p>
                <p className="text-sm text-zinc-400">
                    WireGuard needs root once. Connect installs it itself if <code>{server.username}</code> has
                    passwordless sudo; otherwise run this once on the server, then click Connect again:
                </p>
                <pre className="overflow-x-auto rounded-lg bg-black p-3 font-mono text-xs text-zinc-300 select-all">
                    {bootstrap}
                </pre>
                <details className="text-sm text-zinc-400">
                    <summary className="cursor-pointer">What that script does as root</summary>
                    <p className="mt-2">
                        It installs wireguard-tools, then a helper at /usr/local/sbin/rizzy-wg, and a sudoers rule that
                        lets {server.username} run that helper and nothing else as root. The helper only writes
                        /etc/wireguard/rizzy.conf and restarts that one interface, and refuses any config line that
                        could run a command. On the gateway it also turns on IP forwarding and adds two iptables rules
                        for its UDP port and for traffic between servers.
                    </p>
                    <pre className="mt-2 max-h-96 overflow-auto rounded-lg bg-black p-3 font-mono text-xs text-zinc-300">
                        {bootstrapScript}
                    </pre>
                </details>

                <Form
                    action={`/servers/${server.uuid}/gateway`}
                    method="put"
                    className="flex flex-wrap items-end gap-2 border-t border-zinc-800 pt-3"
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
                <p className="text-xs text-zinc-500">
                    The gateway is the one machine with an open UDP port, such as a VPS or a home server behind a
                    forwarded port. For a VPS, also allow UDP 51820 in the provider&apos;s firewall (Oracle: the
                    subnet&apos;s security list). After changing the gateway, use Sync network on the Servers page.
                </p>
            </section>

            <section className="card space-y-3">
                <h2 className="font-medium">Reverse proxy</h2>
                {proxy ? (
                    <>
                        <div className="flex flex-wrap items-center gap-3 text-sm">
                            <StatusDot status={proxy.status} />
                            <span>Traefik {proxy.status}</span>
                            {proxy.synced_at && (
                                <span className="text-xs text-zinc-500">last pushed {proxy.synced_at}</span>
                            )}
                            <div className="ml-auto flex gap-2">
                                <button
                                    className="btn-ghost"
                                    disabled={busy}
                                    onClick={() => run(`/proxies/${proxy.uuid}/syncs`)}
                                >
                                    Push config
                                </button>
                                <button
                                    className="btn-danger"
                                    onClick={() =>
                                        window.confirm('Stop and remove the proxy? Certificates stay on the server.') &&
                                        router.delete(`/proxies/${proxy.uuid}`, { preserveScroll: true })
                                    }
                                >
                                    Remove
                                </button>
                            </div>
                        </div>
                        {proxy.status_detail && (
                            <pre className="overflow-x-auto rounded-lg bg-black p-3 font-mono text-xs whitespace-pre-wrap text-zinc-300">
                                {proxy.status_detail}
                            </pre>
                        )}
                        <p className="text-xs text-zinc-500">
                            Attach domains from a service&apos;s page. DNS records point at{' '}
                            {publicAddress ?? 'nothing yet: set a public endpoint above'}.
                        </p>
                        <OutsideRoutes proxy={proxy} routes={outsideRoutes} />
                        <LocalNames proxy={proxy} wgAddress={server.wg_address} />
                    </>
                ) : (
                    <Form
                        action={`/servers/${server.uuid}/proxy`}
                        method="post"
                        options={{ preserveScroll: true }}
                        className="space-y-3"
                    >
                        {({ errors, processing }) => (
                            <>
                                <p className="text-sm text-zinc-400">
                                    Installs Traefik here as a rootless Quadlet. It serves your services&apos; domains
                                    on ports 80 and 443, reaches them over WireGuard, and gets and renews Let&apos;s
                                    Encrypt certificates itself. Pick a machine with open ports, such as your VPS;
                                    services on machines without open ports are reached through it.
                                </p>
                                <div className="flex flex-wrap items-end gap-2">
                                    <div className="min-w-64 flex-1">
                                        <Field
                                            label="Email for Let's Encrypt (optional)"
                                            name="acme_email"
                                            type="email"
                                            error={errors.acme_email}
                                        />
                                    </div>
                                    <button className="btn" disabled={processing}>
                                        {processing ? 'Installing…' : 'Install proxy'}
                                    </button>
                                </div>
                                <p className="text-xs text-zinc-500">
                                    Needs WireGuard connected. The rizzy-wg helper lets the hub&apos;s user bind ports
                                    80 and up and opens the proxy&apos;s ports in iptables; on a VPS, also allow TCP 80
                                    and 443 in the provider&apos;s firewall (Oracle: the subnet&apos;s security list).
                                </p>
                            </>
                        )}
                    </Form>
                )}
            </section>

            <Form
                action={`/servers/${server.uuid}`}
                method="put"
                className="card grid gap-2 sm:grid-cols-[1fr_1fr_8rem_6rem_auto] sm:items-end"
            >
                {({ errors, processing }) => (
                    <>
                        <Field label="Name" name="name" defaultValue={server.name} error={errors.name} />
                        <Field label="Real address" name="host" defaultValue={server.host} error={errors.host} />
                        <Field
                            label="SSH user"
                            name="username"
                            defaultValue={server.username}
                            error={errors.username}
                        />
                        <Field label="Port" name="port" type="number" defaultValue={server.port} error={errors.port} />
                        <button className="btn-ghost" disabled={processing}>
                            Save
                        </button>
                        <p className="text-xs text-zinc-500 sm:col-span-5">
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
                                window.confirm(
                                    `Restore the newest backup of ${restorable.join(', ')} onto ${server.name}? Their current volumes there are overwritten.`,
                                ) && run(`/servers/${server.uuid}/restores`)
                            }
                        >
                            Restore all
                        </button>
                    </div>
                    <p className="text-sm text-zinc-400">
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
                        window.confirm(`Remove ${server.name}, its keys and its WireGuard interface?`) &&
                        router.delete(`/servers/${server.uuid}`)
                    }
                >
                    Remove server
                </button>
            </div>
        </AppLayout>
    );
}

function LocalNames({ proxy, wgAddress }: { proxy: ServerProxy; wgAddress: string | null }) {
    const resolvers = [proxy.lan_address, wgAddress].filter(Boolean).join(' or ');

    return (
        <Form
            action={`/proxies/${proxy.uuid}`}
            method="put"
            options={{ preserveScroll: true }}
            className="space-y-3 border-t border-zinc-800 pt-3"
        >
            {({ errors, processing }) => (
                <>
                    <h3 className="text-sm font-medium">LAN and WireGuard names</h3>
                    <div className="grid gap-2 sm:grid-cols-[1fr_1fr_auto] sm:items-end">
                        <Field
                            label="LAN address of this server"
                            name="lan_address"
                            placeholder="192.168.1.5"
                            defaultValue={proxy.lan_address ?? ''}
                            error={errors.lan_address}
                        />
                        <Field
                            label="Forward other names to"
                            name="dns_upstream"
                            defaultValue={proxy.dns_upstream}
                            error={errors.dns_upstream}
                        />
                        <button className="btn" disabled={processing}>
                            {processing ? 'Saving…' : 'Save'}
                        </button>
                    </div>
                    <label className="flex items-center gap-2 text-sm">
                        <input type="checkbox" name="dns" value="1" defaultChecked={proxy.dns} /> Run a DNS server here
                        (CoreDNS) that answers every .internal and LAN name and forwards the rest
                    </label>
                    <p className="text-xs text-zinc-500">
                        {proxy.dns && resolvers
                            ? `Point your router's DNS, or a single device's, at ${resolvers}. `
                            : 'Once on, point your router or a device at this server for DNS. '}
                        If this machine goes down, so does name lookup for whoever uses it, so run a second DNS server
                        on another proxy and give the router both. Trust the hub&apos;s authority once per device:{' '}
                        <a href="/certificate-authority" className="text-emerald-400 hover:underline">
                            download it
                        </a>
                        .
                    </p>
                </>
            )}
        </Form>
    );
}

function OutsideRoutes({ proxy, routes }: { proxy: ServerProxy; routes: OutsideRoute[] }) {
    const [protocol, setProtocol] = useState<'http' | 'tcp' | 'udp'>('http');
    const raw = protocol !== 'http';

    return (
        <div className="space-y-3 border-t border-zinc-800 pt-3">
            <h3 className="text-sm font-medium">Routes to services outside the hub</h3>
            {routes.map((route) => (
                <div key={route.uuid} className="flex flex-wrap items-center gap-3 text-sm">
                    <span className="font-mono">
                        {route.protocol === 'http'
                            ? `https://${route.hostname}`
                            : `${route.hostname}:${route.public_port}`}
                    </span>
                    <span className="text-zinc-400">
                        → {route.target_https ? 'https://' : ''}
                        {route.target_host}:{route.port}
                        {route.scope === 'lan' && ', LAN only'}
                    </span>
                    <button
                        className="btn-ghost ml-auto"
                        onClick={() =>
                            window.confirm(`Remove ${route.hostname}?`) &&
                            router.delete(`/service-domains/${route.uuid}`, { preserveScroll: true })
                        }
                    >
                        Remove
                    </button>
                </div>
            ))}
            <Form
                action={`/proxies/${proxy.uuid}/routes`}
                method="post"
                resetOnSuccess
                options={{ preserveScroll: true }}
                className="grid gap-2 sm:grid-cols-6 sm:items-end"
            >
                {({ errors, processing }) => (
                    <>
                        <label className="sm:col-span-2">
                            <span className="label">Hostname</span>
                            <input name="hostname" className="input" placeholder="mail.example.com" required />
                            {errors.hostname && <p className="error">{errors.hostname}</p>}
                        </label>
                        <label>
                            <span className="label">Reach</span>
                            <select name="scope" className="input">
                                <option value="public">Internet</option>
                                <option value="lan">LAN</option>
                            </select>
                            {errors.scope && <p className="error">{errors.scope}</p>}
                        </label>
                        <label>
                            <span className="label">Type</span>
                            <select
                                name="protocol"
                                className="input"
                                value={protocol}
                                onChange={(e) => setProtocol(e.target.value as 'http' | 'tcp' | 'udp')}
                            >
                                <option value="http">HTTPS</option>
                                <option value="tcp">Raw TCP</option>
                                <option value="udp">Raw UDP</option>
                            </select>
                        </label>
                        <Field
                            label="Target address"
                            name="target_host"
                            placeholder="127.0.0.1"
                            error={errors.target_host}
                        />
                        <Field
                            label="Target port"
                            name="port"
                            type="number"
                            min={1}
                            max={65535}
                            required
                            error={errors.port}
                        />
                        {raw ? (
                            <Field
                                label="Public port"
                                name="public_port"
                                type="number"
                                min={1}
                                max={65535}
                                placeholder="same"
                                error={errors.public_port}
                            />
                        ) : (
                            <label className="flex items-center gap-2 text-sm sm:col-span-2">
                                <input type="checkbox" name="target_https" value="1" /> Target speaks HTTPS (not
                                verified)
                            </label>
                        )}
                        <div className={raw ? 'sm:col-span-5' : 'sm:col-span-4'}>
                            <button className="btn" disabled={processing}>
                                {processing ? 'Adding…' : 'Add route'}
                            </button>
                        </div>
                        <p className="text-xs text-zinc-500 sm:col-span-6">
                            For things already running here that the hub didn&apos;t deploy, such as a Docker or Podman
                            container or a system service. Point it at the port they publish; 127.0.0.1 is this server.
                            A web interface still on port 80 or 443 must move first (Mailcow: HTTP_BIND and
                            HTTPS_BIND=127.0.0.1, HTTP_PORT=8080, HTTPS_PORT=8443). Ports another program already holds,
                            such as a mail server&apos;s own 25 or 993, are refused: those keep working without the
                            proxy.
                        </p>
                    </>
                )}
            </Form>
        </div>
    );
}
