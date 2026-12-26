import { Link } from '@inertiajs/react';
import { useState } from 'react';

import { DomainForm } from '@/components/network/DomainForm';
import type { AuthentikInstall } from '@/components/network/GuardDialog';
import { useHostActions } from '@/components/network/HostList';
import { reachGrouping, serviceHostColumns } from '@/components/network/hosts';
import type { Guard, Host } from '@/components/network/hosts';
import type { ProxyChoice } from '@/components/network/ProxyField';
import { noteOf, shownState } from '@/components/sso/connections';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import SectionHeader from '@/components/ui/SectionHeader';
import Status from '@/components/ui/Status';
import { useFollow } from '@/lib/useFollow';
import type { ProjectService } from '@/types';
import type { Connection } from '@/types/sso';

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
    /** Null for a service without a sign-in the hub can connect. */
    connection: Connection | null;
    /** What can stand in front of a domain. */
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
            {signIn.connection && <SignInLine connection={signIn.connection} />}
        </>
    );
}

/** How the app's own sign-in stands. It is connected where everything is: on the Single sign-on page. */
function SignInLine({ connection }: { connection: Connection }) {
    const note = noteOf(connection);

    return (
        <p className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm">
            <span className="text-fg-muted">Sign-in through Authentik</span>
            <Status value={shownState(connection)} />
            {note && <span className="max-w-prose text-fg-muted">{note}</span>}
            <Link href="/sso" className="tap text-accent-ink hover:underline">
                Open Single sign-on
            </Link>
        </p>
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
