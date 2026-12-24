import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import StatusDot from '@/components/StatusDot';
import { Checkbox } from '@/components/ui/base/checkbox';
import Pagination, { usePagination } from '@/components/ui/Pagination';
import Reason from '@/components/ui/Reason';
import { confirm } from '@/lib/confirm';
import { reachFor } from '@/lib/reach';
import type { ProjectService } from '@/types';

export interface DomainRow {
    domain: {
        uuid: string;
        hostname: string;
        protocol: 'http' | 'tcp' | 'udp';
        scope: Scope;
        port: number;
        public_port: number;
        srv_service: string | null;
        proxied: boolean;
        managed: boolean;
        /** Someone asked for a sign-in in front of it. */
        guarded: boolean;
    };
    server: string;
    proxy_status: string;
    records: string[];
    authentik: string | null;
}

interface AuthentikInstall {
    uuid: string;
    name: string;
    project: string;
    /** Why nothing new can be connected to it. */
    blocked: string | null;
}

export interface SignIn {
    client: string | null;
    linked: string | null;
    /** Still set up for an Authentik that is gone. */
    stranded: boolean;
    installs: AuthentikInstall[];
}

export interface ProxyChoice {
    uuid: string;
    server: string;
    address: string | null;
    lan_address: string | null;
}

type Scope = 'public' | 'lan' | 'internal';

const scopeLabel: Record<Scope, string> = {
    public: 'internet',
    lan: 'LAN',
    internal: 'WireGuard only',
};

export default function DomainsTab({
    service,
    domains,
    proxies,
    signIn,
}: {
    service: ProjectService;
    domains: DomainRow[];
    proxies: ProxyChoice[];
    signIn: SignIn;
}) {
    return (
        <>
            <Domains service={service} domains={domains} proxies={proxies} installs={signIn.installs} />
            {signIn.client && <SignInPanel service={service} signIn={signIn} />}
        </>
    );
}

function SignInPanel({ service, signIn }: { service: ProjectService; signIn: SignIn }) {
    const linked = signIn.installs.find((install) => install.uuid === signIn.linked);
    const ready = signIn.installs.filter((install) => !install.blocked);
    const ownLogin = (
        <button
            type="button"
            className="btn-ghost"
            onClick={() => router.delete(`/services/${service.uuid}/sign-in`, { preserveScroll: true })}
        >
            Use its own login
        </button>
    );

    return (
        <section className="card space-y-3">
            <h2 className="font-medium">Single sign-on</h2>
            {signIn.stranded && (
                <div className="space-y-2">
                    <Reason>
                        The Authentik {signIn.client} signed in through is gone, but it still offers that sign-in.
                    </Reason>
                    {ownLogin}
                </div>
            )}
            {signIn.installs.length === 0 ? (
                <p className="text-sm text-fg-subtle">
                    Set up Authentik on the{' '}
                    <Link href="/sso" className="text-accent-ink hover:underline">
                        Single sign-on
                    </Link>{' '}
                    page, and {signIn.client} can sign in through it.
                </p>
            ) : (
                <>
                    <p className="text-sm text-fg-muted">
                        {linked
                            ? `${signIn.client} signs in through ${linked.name}. Authentik's admins are admins here too.`
                            : `${signIn.client} uses its own login. Link it and people sign in with their Authentik account; Authentik's admins become admins here.`}
                    </p>
                    <Form
                        action={`/services/${service.uuid}/sign-in`}
                        method="post"
                        options={{ preserveScroll: true }}
                        className="flex flex-wrap items-end gap-3"
                    >
                        {({ errors, processing }) => (
                            <>
                                <label className="min-w-56">
                                    <span className="label">Authentik</span>
                                    <select
                                        name="authentik"
                                        className="input"
                                        defaultValue={signIn.linked ?? ready[0]?.uuid}
                                    >
                                        {signIn.installs.map((install) => (
                                            <option
                                                key={install.uuid}
                                                value={install.uuid}
                                                disabled={!!install.blocked}
                                            >
                                                {install.name} ({install.project}){install.blocked && ', not ready'}
                                            </option>
                                        ))}
                                    </select>
                                    {errors.authentik && <p className="error">{errors.authentik}</p>}
                                </label>
                                <button className="btn" disabled={processing || ready.length === 0}>
                                    {linked ? 'Link again' : 'Sign in through Authentik'}
                                </button>
                                {linked && ownLogin}
                            </>
                        )}
                    </Form>
                    {ready.length === 0 && <Reason>{signIn.installs[0].blocked}</Reason>}
                    <p className="text-xs text-fg-subtle">
                        Authentik's address (its ROOT_URL) must open in your browser and from {signIn.client}'s server,
                        so give Authentik a domain first.
                    </p>
                </>
            )}
        </section>
    );
}

function Domains({
    service,
    domains,
    proxies,
    installs,
}: {
    service: ProjectService;
    domains: DomainRow[];
    proxies: ProxyChoice[];
    installs: AuthentikInstall[];
}) {
    const [protocol, setProtocol] = useState<'http' | 'tcp' | 'udp'>('http');
    const [wireguardOnly, setWireguardOnly] = useState(false);
    const [hostname, setHostname] = useState('');
    const scope: Scope = wireguardOnly ? 'internal' : (reachFor(hostname) ?? 'public');
    const raw = protocol !== 'http';
    const local = scope !== 'public';
    const page = usePagination(domains, 'service-domains');

    return (
        <section className="card space-y-3">
            <h2 className="font-medium">Domains</h2>
            {domains.length === 0 && <p className="text-sm text-fg-subtle">No domains yet.</p>}
            {page.items.map(({ domain, server, proxy_status, records, authentik }) => (
                <div
                    key={domain.uuid}
                    className="flex items-start gap-3 border-t border-line pt-3 text-sm first-of-type:border-0 first-of-type:pt-0"
                >
                    <span className="mt-1.5 shrink-0">
                        <StatusDot status={proxy_status} />
                    </span>
                    <div className="min-w-0 flex-1 space-y-1">
                        {domain.protocol !== 'http' ? (
                            <p className="font-mono">
                                {domain.hostname}:{domain.public_port}
                            </p>
                        ) : (
                            <p>
                                <a
                                    href={`https://${domain.hostname}`}
                                    target="_blank"
                                    rel="noreferrer"
                                    className="font-mono text-accent-ink hover:underline"
                                >
                                    https://{domain.hostname}
                                </a>
                            </p>
                        )}
                        <p className="text-xs text-fg-subtle">
                            {domain.protocol.toUpperCase()} → port {domain.port} via {server},{' '}
                            {scopeLabel[domain.scope]}
                            {domain.proxied && ', Cloudflare proxied'} ·{' '}
                            {domain.scope !== 'public'
                                ? 'answered by the hub DNS'
                                : records.length > 0
                                  ? `DNS: ${records.join(', ')}`
                                  : 'DNS managed by you'}
                        </p>
                        {domain.protocol === 'http' && (installs.length > 0 || domain.guarded) && (
                            <select
                                aria-label={`Sign-in in front of ${domain.hostname}`}
                                className="input w-auto max-w-full py-1 text-xs"
                                value={authentik ?? (domain.guarded ? 'gone' : '')}
                                onChange={(e) =>
                                    router.put(
                                        `/service-domains/${domain.uuid}/guard`,
                                        { authentik: e.target.value },
                                        { preserveScroll: true },
                                    )
                                }
                            >
                                <option value="">Open to everyone</option>
                                {domain.guarded && !authentik && (
                                    <option value="gone" disabled>
                                        Closed: its Authentik is gone
                                    </option>
                                )}
                                {installs.map((install) => (
                                    <option
                                        key={install.uuid}
                                        value={install.uuid}
                                        disabled={!!install.blocked && install.uuid !== authentik}
                                    >
                                        Sign in with {install.name}
                                        {install.blocked && ' (setup not ready)'}
                                    </option>
                                ))}
                            </select>
                        )}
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
            <Pagination state={page} label="Domains" />

            {proxies.length === 0 ? (
                <p className="text-sm text-fg-subtle">Install a reverse proxy first, on the Proxy page.</p>
            ) : (
                <Form
                    action={`/services/${service.uuid}/domains`}
                    method="post"
                    resetOnSuccess
                    onSuccess={() => setHostname('')}
                    options={{ preserveScroll: true }}
                    className="grid gap-3 border-t border-line pt-3 sm:grid-cols-6"
                >
                    {({ errors, processing }) => (
                        <>
                            <label className="flex items-center gap-2 self-end pb-2 text-sm">
                                <Checkbox
                                    name="wireguard_only"
                                    value="1"
                                    checked={wireguardOnly}
                                    onCheckedChange={(checked) => {
                                        setWireguardOnly(checked);
                                        if (checked && protocol === 'udp') setProtocol('tcp');
                                    }}
                                />{' '}
                                WireGuard only
                            </label>
                            <label className="sm:col-span-2">
                                <span className="label">Hostname</span>
                                {scope === 'internal' ? (
                                    <input
                                        className="input"
                                        value={service.internal_host ?? 'assigned on attach'}
                                        disabled
                                        readOnly
                                    />
                                ) : (
                                    <input
                                        name="hostname"
                                        className="input"
                                        placeholder="web.example.com or mail.lan"
                                        value={hostname}
                                        onChange={(e) => setHostname(e.target.value)}
                                        required
                                    />
                                )}
                                {!wireguardOnly && reachFor(hostname) && (
                                    <p className="mt-1 text-xs text-fg-subtle">Reach: {scopeLabel[scope]}</p>
                                )}
                                {errors.hostname && <p className="error">{errors.hostname}</p>}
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
                                    <option value="udp" disabled={wireguardOnly}>
                                        Raw UDP
                                    </option>
                                </select>
                                {errors.protocol && <p className="error">{errors.protocol}</p>}
                            </label>
                            <label>
                                <span className="label">Service port</span>
                                <input name="port" type="number" min={1} max={65535} className="input" required />
                                {errors.port && <p className="error">{errors.port}</p>}
                            </label>
                            <label className="sm:col-span-2">
                                <span className="label">Proxy</span>
                                <select name="proxy" className="input">
                                    {proxies.map((proxy) => (
                                        <option key={proxy.uuid} value={proxy.uuid}>
                                            {proxy.server}
                                            {scope === 'lan'
                                                ? ` (${proxy.lan_address ?? 'no LAN address'})`
                                                : proxy.address
                                                  ? ` (${proxy.address})`
                                                  : ''}
                                        </option>
                                    ))}
                                </select>
                                {errors.proxy && <p className="error">{errors.proxy}</p>}
                            </label>
                            {raw ? (
                                <>
                                    <label>
                                        <span className="label">Public port</span>
                                        <input
                                            name="public_port"
                                            type="number"
                                            min={1}
                                            max={65535}
                                            className="input"
                                            placeholder="same"
                                        />
                                        {errors.public_port && <p className="error">{errors.public_port}</p>}
                                    </label>
                                    {!local && (
                                        <label className="sm:col-span-2">
                                            <span className="label">SRV service (optional)</span>
                                            <input name="srv_service" className="input" placeholder="minecraft" />
                                            {errors.srv_service && <p className="error">{errors.srv_service}</p>}
                                        </label>
                                    )}
                                </>
                            ) : local ? null : (
                                <label className="flex items-center gap-2 text-sm sm:col-span-3">
                                    <Checkbox name="proxied" value="1" /> Cloudflare proxy (set SSL to Full (strict))
                                </label>
                            )}
                            <p className="text-xs text-fg-subtle sm:col-span-6">
                                Service port is the port the service publishes on its server (8080 for
                                &quot;8080:80&quot;).{' '}
                                {raw
                                    ? local
                                        ? 'The port only listens on the proxy’s LAN or WireGuard address.'
                                        : 'Raw ports skip TLS and are never Cloudflare proxied.'
                                    : local
                                      ? 'Signed by the hub’s own authority: install it once per device from the Domains page.'
                                      : 'Names in a connected DNS account get a wildcard certificate from the hub; others get one from the proxy.'}
                            </p>
                            <div className="sm:col-span-6">
                                <button className="btn" disabled={processing}>
                                    {processing ? 'Attaching…' : 'Attach domain'}
                                </button>
                            </div>
                        </>
                    )}
                </Form>
            )}
        </section>
    );
}
