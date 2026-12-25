import { router } from '@inertiajs/react';
import { useMemo, useState } from 'react';
import type { ReactNode } from 'react';

import GuardDialog, { guardReason } from '@/components/network/GuardDialog';
import type { AuthentikInstall } from '@/components/network/GuardDialog';
import { addressOf, hostColumns, hostGroupings, urlOf } from '@/components/network/hosts';
import type { Host } from '@/components/network/hosts';
import { usePending } from '@/components/network/usePending';
import DataList from '@/components/ui/list/DataList';
import type { DataListProps, RowActions } from '@/components/ui/list/DataList';

export interface DnsZones {
    names: string[];
    /** Accounts that didn't answer. */
    unread: string[];
}

/** What can be done to a host, for every list that shows some. Render `dialog` next to the list. */
export function useHostActions(installs: AuthentikInstall[], onServicePage = false) {
    const [guarding, setGuarding] = useState<Host | null>(null);
    const [pending, during] = usePending();

    const actions = (host: Host): RowActions => ({
        menu: [
            !onServicePage &&
                host.service && {
                    label: 'Open the service',
                    icon: 'projects',
                    href: `/services/${host.service.uuid}?tab=domains`,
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
        dialog: <GuardDialog host={guarding} installs={installs} onClose={() => setGuarding(null)} />,
    };
}

/** Every name the proxies serve. */
export default function HostList({
    hosts,
    zones,
    installs,
    empty,
}: {
    hosts: Host[];
    /** Read live from the DNS accounts, so missing at first. */
    zones?: DnsZones;
    installs: AuthentikInstall[];
    empty: ReactNode;
}) {
    // Removing a host answers with a page whose zones are still being read; the old ones do meanwhile.
    const [known, setKnown] = useState(zones);
    if (zones && zones !== known) setKnown(zones);

    const columns = useMemo(() => hostColumns(hosts, known?.names), [hosts, known]);
    const groupings = useMemo(() => hostGroupings(hosts, known?.names, known?.unread ?? []), [hosts, known]);
    const { list, dialog } = useHostActions(installs);
    // A link to one domain's hosts would say "No hosts match" until the zones are in.
    const waiting = !known && new URLSearchParams(window.location.search).has('hosts.f.domain');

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
                empty={empty}
            />
            {dialog}
        </>
    );
}
