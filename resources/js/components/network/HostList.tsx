import { router } from '@inertiajs/react';
import { useMemo, useState } from 'react';
import type { ReactNode } from 'react';

import EditHostDialog from '@/components/network/EditHostDialog';
import GuardDialog, { guardReason } from '@/components/network/GuardDialog';
import type { AuthentikInstall } from '@/components/network/GuardDialog';
import { addressOf, hostColumns, hostGroupings, urlOf } from '@/components/network/hosts';
import type { Host, ProxyChoice } from '@/components/network/hosts';
import { useDeferred } from '@/components/network/useDeferred';
import { usePending } from '@/components/network/usePending';
import DataList from '@/components/ui/list/DataList';
import type { DataListProps, RowActions } from '@/components/ui/list/DataList';
import { useFollow } from '@/lib/useFollow';

export interface DnsZones {
    names: string[];
    /** Accounts that didn't answer. */
    unread: string[];
}

/** What can be done to a host, for every list that shows some. Render `dialog` next to the list. */
export function useHostActions(
    installs: AuthentikInstall[],
    /** Where an outside route can be reached from; a service's own page has none. */
    proxies: ProxyChoice[],
    onServicePage = false,
) {
    const [guarding, setGuarding] = useState<Host | null>(null);
    const [edited, setEdited] = useState<Host | null>(null);
    const [editing, setEditing] = useState(false);
    const [pending, during] = usePending();

    const actions = (host: Host): RowActions => ({
        menu: [
            !onServicePage &&
                host.service && {
                    label: 'Open the service',
                    icon: 'services',
                    href: `/services/${host.service.uuid}?tab=domains`,
                },
            {
                label: 'Edit',
                icon: 'note',
                onSelect: () => {
                    setEdited(host);
                    setEditing(true);
                },
            },
            {
                label: 'Change the sign-in',
                icon: 'sso',
                reason: guardReason(host, installs),
                onSelect: () => setGuarding(host),
            },
            {
                label: 'Remove',
                icon: 'delete',
                danger: true,
                confirm: `Remove ${addressOf(host)}? It stops answering at once.`,
                reason: host.managed ? 'Kept by the hub. It goes when the service is removed.' : null,
                // Takes seconds: the DNS records go first, then the proxy gets its new config over SSH.
                onSelect: () => router.delete(`/service-domains/${host.uuid}`, during(host.uuid, 'removing')),
            },
        ],
    });
    const list = {
        rowId: (host: Host) => host.uuid,
        href: urlOf,
        noun: ['host', 'hosts'],
        pending: (host: Host) => pending(host.uuid),
        actions,
    } satisfies Partial<DataListProps<Host>>;

    return {
        /** Spread into the DataList. */
        list,
        dialog: (
            <>
                <EditHostDialog host={edited} open={editing} proxies={proxies} onClose={() => setEditing(false)} />
                <GuardDialog host={guarding} installs={installs} onClose={() => setGuarding(null)} />
            </>
        ),
    };
}

/** Every name the proxies serve. */
export default function HostList({
    hosts,
    zones,
    installs,
    proxies,
    empty,
}: {
    hosts: Host[];
    /** Read live from the DNS accounts, so missing at first. */
    zones?: DnsZones;
    installs: AuthentikInstall[];
    proxies: ProxyChoice[];
    empty: ReactNode;
}) {
    const { known, error } = useDeferred('zones', zones, 'the DNS zones, so hosts are not sorted by domain');
    const failed = Boolean(error);
    const columns = useMemo(() => hostColumns(hosts, known?.names), [hosts, known]);
    const groupings = useMemo(
        () => hostGroupings(hosts, known?.names ?? (failed ? [] : undefined), known?.unread ?? []),
        [hosts, known, failed],
    );
    const { list, dialog } = useHostActions(installs, proxies);
    useFollow(
        hosts.some((host) => host.guard === 'setup' || host.guard === 'starting'),
        ['hosts'],
    );
    // A link to one domain's hosts would say "No hosts match" until the zones are in.
    const waiting = !known && !failed && new URLSearchParams(window.location.search).has('hosts.f.domain');

    return (
        <>
            <DataList
                {...list}
                id="hosts"
                label="Hosts"
                columns={columns}
                groupings={groupings}
                initial={{ group: 'reach', sort: [{ id: 'host', desc: false }] }}
                source={{ kind: 'client', rows: waiting ? [] : hosts }}
                loading={waiting}
                error={error}
                empty={empty}
            />
            {dialog}
        </>
    );
}
