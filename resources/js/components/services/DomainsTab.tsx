import { Link } from '@inertiajs/react';
import { useState } from 'react';

import { DomainForm } from '@/components/network/DomainForm';
import type { AuthentikInstall } from '@/components/network/GuardDialog';
import { useHostActions } from '@/components/network/HostList';
import { serviceHostColumns } from '@/components/network/hosts';
import type { Guard, Host } from '@/components/network/hosts';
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
        | 'on_lan'
        | 'guard'
        | 'authentik'
        | 'certificate'
        | 'records'
        | 'service'
        | 'project'
        | 'server'
        | 'proxy'
        | 'proxy_status'
    >;
    on_lan: boolean | null;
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
    machine,
    domains,
    signIn,
}: {
    service: ProjectService;
    domains: DomainRow[];
    /** Where the service runs: `local`, or a server's UUID. */
    machine: string;
    signIn: SignIn;
}) {
    return (
        <>
            <Domains service={service} machine={machine} domains={domains} installs={signIn.installs} />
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
    machine,
    domains,
    installs,
}: {
    service: ProjectService;
    domains: DomainRow[];
    /** Where the service runs: `local`, or a server's UUID. */
    machine: string;
    installs: AuthentikInstall[];
}) {
    const [adding, setAdding] = useState(false);
    const { list, dialog } = useHostActions(installs, [], true);
    const hosts = domains.map((row) => hostOf(row, service));
    useFollow(
        domains.some((row) => row.guard === 'setup' || row.guard === 'starting'),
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
                description={domains.length > 0 && 'The addresses this service answers on, and who can open each.'}
                actions={domains.length > 0 && add}
            />
            <DataList
                {...list}
                id="service-domains"
                label="Domains"
                noun={['domain', 'domains']}
                columns={serviceHostColumns}
                initial={{ sort: [{ id: 'host', desc: false }] }}
                source={{ kind: 'client', rows: hosts }}
                empty={
                    <EmptyState icon="domains" title="No domains yet">
                        <p className="mb-4">A domain opens this service over HTTPS, or on a raw port.</p>
                        {add}
                    </EmptyState>
                }
            />
            {dialog}
            <Dialog
                open={adding}
                onClose={() => setAdding(false)}
                title="Add a domain"
                description="A proxy takes its traffic and passes it to this service over WireGuard."
            >
                <DomainForm service={service} machine={machine} onClose={() => setAdding(false)} />
            </Dialog>
        </section>
    );
}

function hostOf(
    { domain, on_lan, guard, server, proxy, proxy_status, records, authentik }: DomainRow,
    service: ProjectService,
): Host {
    return {
        ...domain,
        on_lan,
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
