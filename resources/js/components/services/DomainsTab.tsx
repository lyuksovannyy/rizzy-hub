import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import DialogActions from '@/components/network/DialogActions';
import type { AuthentikInstall } from '@/components/network/GuardDialog';
import { useHostActions } from '@/components/network/HostList';
import { protocolLabel, reachGrouping, serviceHostColumns } from '@/components/network/hosts';
import type { Guard, Host, Protocol } from '@/components/network/hosts';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import Reason from '@/components/ui/Reason';
import SelectField from '@/components/ui/SelectField';
import { reachFor, reachLabel } from '@/lib/reach';
import { useFollow } from '@/lib/useFollow';
import type { ProjectService } from '@/types';

export interface DomainRow {
    domain: Omit<
        Host,
        'guard' | 'authentik' | 'certificate' | 'records' | 'service' | 'project' | 'server' | 'proxy_status'
    >;
    guard: Guard;
    server: string;
    proxy_status: string;
    records: string[];
    authentik: string | null;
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
    const [adding, setAdding] = useState(false);
    const { list, dialog } = useHostActions(installs, true);
    const hosts = domains.map((row) => hostOf(row, service));
    useFollow(
        domains.some((row) => row.guard === 'setup'),
        ['domains'],
    );
    const add = (
        <Button type="button" icon="add" onClick={() => setAdding(true)}>
            Add domain
        </Button>
    );

    return (
        <section aria-labelledby="domains-title" className="space-y-3">
            <div className="flex flex-wrap items-center gap-2">
                <h2 id="domains-title" className="mr-auto text-base font-medium">
                    Domains
                </h2>
                {proxies.length > 0 && domains.length > 0 && add}
            </div>
            <DataList
                {...list}
                id="service-domains"
                label="Domains"
                noun={['domain', 'domains']}
                columns={serviceHostColumns}
                groupings={[openReachGrouping]}
                initial={{ group: 'reach', sort: [{ id: 'host', desc: false }] }}
                source={{ kind: 'client', rows: hosts }}
                empty={
                    <EmptyState icon="domains" title="No domains yet">
                        {proxies.length > 0 ? (
                            <>
                                <p className="mb-4">A domain opens this service over HTTPS, or on a raw port.</p>
                                {add}
                            </>
                        ) : (
                            <p>
                                A domain needs a proxy.{' '}
                                <Link href="/proxies" className="underline">
                                    Install one
                                </Link>{' '}
                                first.
                            </p>
                        )}
                    </EmptyState>
                }
            />
            {dialog}
            <Dialog
                open={adding}
                onClose={() => setAdding(false)}
                title="Add a domain"
                description="The proxy takes its traffic and passes it to this service over WireGuard."
            >
                <DomainForm service={service} proxies={proxies} onClose={() => setAdding(false)} />
            </Dialog>
        </section>
    );
}

/** On a service's page nothing is folded: a WireGuard name may be all it has. */
const openReachGrouping = {
    ...reachGrouping,
    groups: reachGrouping.groups?.map((group) => ({ ...group, collapsed: false })),
};

function hostOf({ domain, guard, server, proxy_status, records, authentik }: DomainRow, service: ProjectService): Host {
    return {
        ...domain,
        guard,
        authentik,
        records,
        service: { uuid: service.uuid, name: service.name },
        project: null,
        server: { uuid: null, name: server },
        proxy_status,
    };
}

/** Mounted with its dialog, so every opening starts empty. */
function DomainForm({
    service,
    proxies,
    onClose,
}: {
    service: ProjectService;
    proxies: ProxyChoice[];
    onClose: () => void;
}) {
    const [protocol, setProtocol] = useState<Protocol>('http');
    const [wireguardOnly, setWireguardOnly] = useState(false);
    const [hostname, setHostname] = useState('');
    const reach = wireguardOnly ? 'internal' : reachFor(hostname);
    const local = reach === 'lan' || reach === 'internal';
    const raw = protocol !== 'http';

    return (
        <Form
            action={`/services/${service.uuid}/domains`}
            method="post"
            options={{ preserveScroll: true }}
            onSuccess={onClose}
            className="space-y-4"
        >
            {({ errors, processing }) => (
                <>
                    <div>
                        {wireguardOnly ? (
                            <Field
                                key="internal"
                                label="Hostname"
                                value={service.internal_host ?? 'chosen by the hub'}
                                readOnly
                                error={errors.hostname}
                            />
                        ) : (
                            <Field
                                key="typed"
                                label="Hostname"
                                name="hostname"
                                placeholder="web.example.com"
                                value={hostname}
                                onChange={(event) => setHostname(event.target.value)}
                                autoComplete="off"
                                autoCapitalize="none"
                                spellCheck={false}
                                required
                                error={errors.hostname}
                            />
                        )}
                        <p className="mt-1.5 text-xs text-fg-muted">
                            {reach
                                ? `Reach: ${reachLabel[reach]}`
                                : 'Names ending in .lan or .home stay on your home network; the rest is on the internet.'}
                        </p>
                    </div>
                    <label className="tap-line flex items-center gap-2 text-sm">
                        <Checkbox
                            name="wireguard_only"
                            value="1"
                            checked={wireguardOnly}
                            onCheckedChange={(checked) => {
                                setWireguardOnly(checked);
                                if (checked && protocol === 'udp') setProtocol('tcp');
                            }}
                        />
                        WireGuard only, under the service&apos;s .internal name
                    </label>
                    <div className="grid gap-4 sm:grid-cols-2">
                        <SelectField
                            label="Type"
                            name="protocol"
                            value={protocol}
                            onChange={(event) => setProtocol(event.target.value as Protocol)}
                            options={(['http', 'tcp', 'udp'] as const).map((value) => ({
                                value,
                                label:
                                    wireguardOnly && value === 'udp'
                                        ? `${protocolLabel.udp}, not over WireGuard`
                                        : protocolLabel[value],
                                disabled: wireguardOnly && value === 'udp',
                            }))}
                            error={errors.protocol}
                        />
                        <div>
                            <Field
                                label="Service port"
                                name="port"
                                type="number"
                                min={1}
                                max={65535}
                                required
                                error={errors.port}
                            />
                            <p className="mt-1.5 text-xs text-fg-muted">
                                Published on its server: 8080 for &quot;8080:80&quot;.
                            </p>
                        </div>
                        {raw && (
                            <Field
                                label="Public port (optional)"
                                name="public_port"
                                type="number"
                                min={1}
                                max={65535}
                                placeholder="same as the service port"
                                error={errors.public_port}
                            />
                        )}
                        {raw && !local && (
                            <Field
                                label="SRV service (optional)"
                                name="srv_service"
                                placeholder="minecraft"
                                autoCapitalize="none"
                                spellCheck={false}
                                error={errors.srv_service}
                            />
                        )}
                    </div>
                    <SelectField
                        label="Proxy"
                        name="proxy"
                        options={proxies.map((proxy) => {
                            const address = reach === 'lan' ? (proxy.lan_address ?? 'no LAN address') : proxy.address;
                            return {
                                value: proxy.uuid,
                                label: address ? `${proxy.server} (${address})` : proxy.server,
                            };
                        })}
                        error={errors.proxy}
                    />
                    {!raw && !local && (
                        <label className="tap-line flex items-center gap-2 text-sm">
                            <Checkbox name="proxied" value="1" /> Proxy through Cloudflare (set SSL to Full (strict))
                        </label>
                    )}
                    <p className="text-xs text-fg-muted">
                        {raw
                            ? local
                                ? 'The port only listens on the proxy’s LAN or WireGuard address.'
                                : 'Raw ports skip TLS and never go through Cloudflare.'
                            : local
                              ? 'Signed by the hub’s own authority: install it once per device from the Domains tab in Network.'
                              : 'Names in a connected DNS account get a wildcard certificate from the hub, others one from the proxy.'}
                    </p>
                    <DialogActions onClose={onClose} processing={processing} label="Add domain" busyLabel="Adding…" />
                </>
            )}
        </Form>
    );
}
