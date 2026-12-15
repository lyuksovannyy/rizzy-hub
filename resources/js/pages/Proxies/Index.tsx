import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import StatusDot from '@/components/StatusDot';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import Pagination, { usePagination } from '@/components/ui/Pagination';
import AppLayout from '@/layouts/AppLayout';
import { reachFor, reachLabel, type Reach } from '@/lib/reach';
import { confirm } from '@/lib/confirm';
import Time from '@/components/ui/Time';
import { Checkbox } from '@/components/ui/base/checkbox';

interface Proxy {
    uuid: string;
    acme_email: string | null;
    lan_address: string | null;
    status: string;
    status_detail: string | null;
    synced_at: string | null;
}

interface Route {
    domain: {
        uuid: string;
        hostname: string;
        protocol: 'http' | 'tcp' | 'udp';
        scope: Reach;
        target_host: string | null;
        target_https: boolean;
        port: number;
        public_port: number;
        managed: boolean;
    };
    service: { uuid: string; name: string } | null;
}

interface ProxyEntry {
    proxy: Proxy;
    server: { uuid: string; name: string; wg_address: string | null };
    publicAddress: string | null;
    routes: Route[];
}

interface Machine {
    uuid: string;
    name: string;
    host: string;
}

export default function ProxiesIndex({ proxies, machines }: { proxies: ProxyEntry[]; machines: Machine[] }) {
    const proxyPage = usePagination(proxies, 'proxies');
    return (
        <AppLayout title="Proxy">
            <PageHeader
                icon="proxy"
                title="Reverse proxy"
                description="Hostnames ending in .lan or .home stay on your home network; every other name is served to the internet."
            />
            <SectionNav section="network" label="Network" />

            {proxies.length === 0 && (
                <p className="text-sm text-fg-subtle">
                    No proxy yet. Pick the machine that will take the traffic below.
                </p>
            )}
            {proxyPage.items.map((entry) => (
                <ProxyCard key={entry.proxy.uuid} entry={entry} single={proxies.length === 1} />
            ))}
            <Pagination state={proxyPage} label="Proxies" />

            {machines.length > 0 ? (
                <Install machines={machines} />
            ) : (
                proxies.length === 0 && (
                    <p className="text-sm text-fg-subtle">
                        Add a server and connect it to WireGuard on the{' '}
                        <Link href="/servers" className="underline">
                            Servers
                        </Link>{' '}
                        page first.
                    </p>
                )
            )}
        </AppLayout>
    );
}

function Install({ machines }: { machines: Machine[] }) {
    return (
        <Form action="/proxies" method="post" options={{ preserveScroll: true }} className="card space-y-3">
            {({ errors, processing }) => (
                <>
                    <h2 className="font-medium">Add a proxy</h2>
                    <p className="text-sm text-fg-muted">
                        Installs Traefik on that machine as a rootless Quadlet. It serves domains on ports 80 and 443,
                        reaches services over WireGuard, and gets and renews Let&apos;s Encrypt certificates itself.
                        Pick a machine with open ports, such as your VPS; services on machines without open ports are
                        reached through it.
                    </p>
                    <div className="grid gap-2 sm:grid-cols-[1fr_1fr_auto] sm:items-end">
                        <label>
                            <span className="label">Machine that routes the traffic</span>
                            <select name="server" className="input">
                                {machines.map((machine) => (
                                    <option key={machine.uuid} value={machine.uuid}>
                                        {machine.name} ({machine.host})
                                    </option>
                                ))}
                            </select>
                            {errors.server && <p className="error">{errors.server}</p>}
                        </label>
                        <Field
                            label="Email for Let's Encrypt (optional)"
                            name="acme_email"
                            type="email"
                            error={errors.acme_email}
                        />
                        <button className="btn" disabled={processing}>
                            {processing ? 'Installing…' : 'Install proxy'}
                        </button>
                    </div>
                    <p className="text-xs text-fg-subtle">
                        Needs WireGuard connected on that machine. The rizzy-wg helper lets the hub&apos;s user bind
                        ports 80 and up and opens the proxy&apos;s ports in iptables; on a VPS, also allow TCP 80 and
                        443 in the provider&apos;s firewall (Oracle: the subnet&apos;s security list).
                    </p>
                </>
            )}
        </Form>
    );
}

function ProxyCard({
    entry: { proxy, server, publicAddress, routes },
    single,
}: {
    entry: ProxyEntry;
    single: boolean;
}) {
    const [busy, setBusy] = useState(false);

    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-center gap-3">
                <StatusDot status={proxy.status} />
                <h2 className="font-medium">
                    <Link href={`/servers/${server.uuid}`} className="hover:underline">
                        {server.name}
                    </Link>
                </h2>
                <span className="text-sm text-fg-muted">Traefik {proxy.status}</span>
                {proxy.synced_at && (
                    <span className="text-xs text-fg-subtle">
                        last pushed <Time value={proxy.synced_at} />
                    </span>
                )}
                <div className="ml-auto flex gap-2">
                    <button
                        className="btn-ghost"
                        disabled={busy}
                        onClick={() =>
                            router.post(
                                `/proxies/${proxy.uuid}/syncs`,
                                {},
                                {
                                    onStart: () => setBusy(true),
                                    onFinish: () => setBusy(false),
                                    preserveScroll: true,
                                },
                            )
                        }
                    >
                        {busy ? 'Pushing…' : 'Push config'}
                    </button>
                    <button
                        className="btn-danger"
                        onClick={() =>
                            void confirm('Stop and remove the proxy? Certificates stay on the server.').then(
                                (yes) => yes && router.delete(`/proxies/${proxy.uuid}`, { preserveScroll: true }),
                            )
                        }
                    >
                        Remove
                    </button>
                </div>
            </div>
            {proxy.status_detail && (
                <pre className="overflow-x-auto rounded-lg border border-line bg-code p-3 font-mono text-xs whitespace-pre-wrap text-fg">
                    {proxy.status_detail}
                </pre>
            )}
            <p className="text-xs text-fg-subtle">
                Internet names point at {publicAddress ?? 'nothing yet: set a public endpoint on the server'}. LAN names
                are served on {proxy.lan_address ?? 'nothing yet: set the LAN address below'}.
            </p>

            <Hosts routes={routes} />
            <LanAddress proxy={proxy} />
            <OutsideRoute proxy={proxy} open={single && routes.length === 0} />
        </section>
    );
}

function Hosts({ routes }: { routes: Route[] }) {
    const page = usePagination(routes, 'proxy-hosts');

    if (routes.length === 0) {
        return (
            <p className="border-t border-line pt-3 text-sm text-fg-subtle">
                No hosts yet. Attach domains from a service&apos;s page, or route to something outside the hub below.
            </p>
        );
    }

    return (
        <div className="space-y-2 border-t border-line pt-3">
            <h3 className="text-sm font-medium">Hosts</h3>
            {page.items.map(({ domain, service }) => (
                <div key={domain.uuid} className="flex items-start gap-3 text-sm">
                    <div className="min-w-0 flex-1">
                        <p className="font-mono">
                            {domain.protocol === 'http'
                                ? `https://${domain.hostname}`
                                : `${domain.hostname}:${domain.public_port}`}
                        </p>
                        <p className="text-fg-muted">
                            →{' '}
                            {service ? (
                                <Link href={`/services/${service.uuid}`} className="text-accent-ink hover:underline">
                                    {service.name}
                                </Link>
                            ) : (
                                <>
                                    {domain.target_https ? 'https://' : ''}
                                    {domain.target_host?.includes(':') ? `[${domain.target_host}]` : domain.target_host}
                                </>
                            )}
                            :{domain.port} <span className="text-xs text-fg-subtle">· {reachLabel[domain.scope]}</span>
                        </p>
                    </div>
                    {domain.managed ? (
                        <span
                            className="shrink-0 text-xs text-fg-subtle"
                            title="The hub gave the service this name. It goes when the service is removed."
                        >
                            Kept by the hub
                        </span>
                    ) : (
                        <button
                            className="tap shrink-0 text-xs text-danger hover:underline"
                            onClick={() =>
                                void confirm(`Remove ${domain.hostname}?`).then(
                                    (yes) =>
                                        yes &&
                                        router.delete(`/service-domains/${domain.uuid}`, {
                                            preserveScroll: true,
                                        }),
                                )
                            }
                        >
                            Remove
                        </button>
                    )}
                </div>
            ))}
            <Pagination state={page} label="Hosts" />
        </div>
    );
}

function LanAddress({ proxy }: { proxy: Proxy }) {
    return (
        <Form
            action={`/proxies/${proxy.uuid}`}
            method="put"
            options={{ preserveScroll: true }}
            className="grid gap-2 border-t border-line pt-3 sm:grid-cols-[1fr_auto] sm:items-end"
        >
            {({ errors, processing }) => (
                <>
                    <Field
                        label="LAN address of this machine (for .lan and .home names)"
                        name="lan_address"
                        placeholder="192.168.1.5"
                        defaultValue={proxy.lan_address ?? ''}
                        error={errors.lan_address}
                    />
                    <button className="btn-ghost" disabled={processing}>
                        {processing ? 'Saving…' : 'Save'}
                    </button>
                </>
            )}
        </Form>
    );
}

function OutsideRoute({ proxy, open }: { proxy: Proxy; open: boolean }) {
    const [protocol, setProtocol] = useState<'http' | 'tcp' | 'udp'>('http');
    const [hostname, setHostname] = useState('');
    const reach = reachFor(hostname);
    const raw = protocol !== 'http';

    return (
        <details className="border-t border-line pt-3" open={open}>
            <summary className="tap cursor-pointer text-sm font-medium">Route to something outside the hub</summary>
            <Form
                action={`/proxies/${proxy.uuid}/routes`}
                method="post"
                resetOnSuccess
                onSuccess={() => setHostname('')}
                options={{ preserveScroll: true }}
                className="mt-3 grid gap-3 sm:grid-cols-6 sm:items-start"
            >
                {({ errors, processing }) => (
                    <>
                        <label className="sm:col-span-4">
                            <span className="label">Hostname</span>
                            <input
                                name="hostname"
                                className="input"
                                placeholder="mail.example.com, nas.lan or nas.internal"
                                value={hostname}
                                onChange={(e) => setHostname(e.target.value)}
                                required
                            />
                            {reach && <p className="mt-1 text-xs text-fg-subtle">{reachLabel[reach]}</p>}
                            {errors.hostname && <p className="error">{errors.hostname}</p>}
                        </label>
                        <label className="sm:col-span-2">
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
                        <div className={raw ? 'sm:col-span-4' : 'sm:col-span-6'}>
                            <Field
                                label="Target"
                                name="target"
                                placeholder={raw ? '127.0.0.1:25565' : '127.0.0.1:8443 or nas.lan'}
                                required
                                error={errors.target ?? errors.port}
                            />
                        </div>
                        {raw && (
                            <div className="sm:col-span-2">
                                <Field
                                    label="Public port"
                                    name="public_port"
                                    type="number"
                                    min={1}
                                    max={65535}
                                    placeholder="same"
                                    error={errors.public_port}
                                />
                            </div>
                        )}
                        <div className="flex flex-wrap items-center gap-x-4 gap-y-2 sm:col-span-6">
                            <button className="btn" disabled={processing}>
                                {processing ? 'Adding…' : 'Add route'}
                            </button>
                            {!raw && (
                                <label className="flex items-center gap-2 text-sm">
                                    <Checkbox name="target_https" value="1" /> Target speaks HTTPS (not verified)
                                </label>
                            )}
                        </div>
                        {errors.proxy && <p className="error sm:col-span-6">{errors.proxy}</p>}
                        <p className="text-xs text-fg-subtle sm:col-span-6">
                            For things already running that the hub didn&apos;t deploy, such as a Docker container or a
                            system service. 127.0.0.1 is this proxy&apos;s machine. An address needs its port
                            (127.0.0.1:8443, [fd00::5]:8443); a name without one gets 443 when the target speaks HTTPS,
                            otherwise 80. .internal names are reachable only over WireGuard. A web interface still on
                            port 80 or 443 must move first (Mailcow: HTTP_BIND and HTTPS_BIND=127.0.0.1, HTTP_PORT=8080,
                            HTTPS_PORT=8443). Ports another program already holds, such as a mail server&apos;s own 25
                            or 993, are refused: those keep working without the proxy.
                        </p>
                    </>
                )}
            </Form>
        </details>
    );
}
