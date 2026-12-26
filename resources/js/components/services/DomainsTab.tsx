import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { DomainForm } from '@/components/network/DomainForm';
import type { AuthentikInstall } from '@/components/network/GuardDialog';
import { useHostActions } from '@/components/network/HostList';
import { reachGrouping, serviceHostColumns } from '@/components/network/hosts';
import type { Guard, Host } from '@/components/network/hosts';
import type { ProxyChoice } from '@/components/network/ProxyField';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import Reason from '@/components/ui/Reason';
import SectionHeader from '@/components/ui/SectionHeader';
import { confirm } from '@/lib/confirm';
import { useFollow } from '@/lib/useFollow';
import type { ProjectService } from '@/types';

export interface DomainRow {
    domain: Omit<
        Host,
        'guard' | 'authentik' | 'certificate' | 'records' | 'service' | 'project' | 'server' | 'proxy' | 'proxy_status'
    >;
    guard: Guard;
    server: string;
    proxy: string;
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
    const disconnect = async () => {
        const question = `Disconnect ${signIn.client} from Authentik? People sign in with their ${signIn.client} password again, and an account made through Authentik may have none.`;
        if (await confirm(question, { action: 'Disconnect' })) {
            router.delete(`/services/${service.uuid}/sign-in`, { preserveScroll: true });
        }
    };
    const ownLogin = (
        <button type="button" className="btn-ghost" onClick={() => void disconnect()}>
            Use its own login
        </button>
    );

    return (
        <section className="card space-y-3">
            <h2 className="text-base font-medium">Single sign-on</h2>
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
                    {ready.length === 0 ? (
                        <>
                            <Reason>{signIn.installs[0].blocked}</Reason>
                            {linked && ownLogin}
                        </>
                    ) : (
                        <>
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
                                                        {install.name} ({install.project})
                                                        {install.blocked && ', not ready'}
                                                    </option>
                                                ))}
                                            </select>
                                            {errors.authentik && <p className="error">{errors.authentik}</p>}
                                        </label>
                                        <button className="btn-ghost" disabled={processing}>
                                            {linked ? 'Link again' : 'Sign in through Authentik'}
                                        </button>
                                        {linked && ownLogin}
                                    </>
                                )}
                            </Form>
                            <p className="text-xs text-fg-subtle">
                                Authentik's address (its ROOT_URL) must open in your browser and from {signIn.client}'s
                                server, so give Authentik a domain first.
                            </p>
                        </>
                    )}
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
    const { list, dialog } = useHostActions(installs, proxies, true);
    const hosts = domains.map((row) => hostOf(row, service));
    useFollow(
        domains.some((row) => row.guard === 'setup'),
        ['domains'],
    );
    const add = (
        <Button type="button" variant="ghost" icon="add" onClick={() => setAdding(true)}>
            Add domain
        </Button>
    );

    return (
        <section className="space-y-3">
            <SectionHeader
                title="Domains"
                titleHidden
                description={domains.length > 0 && 'The addresses this service answers on, by who can reach them.'}
                actions={proxies.length > 0 && domains.length > 0 && add}
            />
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

function hostOf(
    { domain, guard, server, proxy, proxy_status, records, authentik }: DomainRow,
    service: ProjectService,
): Host {
    return {
        ...domain,
        guard,
        authentik,
        records,
        service: { uuid: service.uuid, name: service.name },
        project: null,
        server: { uuid: null, name: server },
        proxy,
        proxy_status,
    };
}
