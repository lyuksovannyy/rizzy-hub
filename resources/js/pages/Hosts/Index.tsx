import { useState } from 'react';

import type { AuthentikInstall } from '@/components/network/GuardDialog';
import HostList from '@/components/network/HostList';
import type { DnsZones } from '@/components/network/HostList';
import type { Host } from '@/components/network/hosts';
import OutsideRouteDialog from '@/components/network/OutsideRouteDialog';
import type { ProxyChoice } from '@/components/network/ProxyField';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import AppLayout from '@/layouts/AppLayout';

export default function HostsIndex({
    hosts,
    proxies,
    installs,
    zones,
}: {
    hosts: Host[];
    proxies: ProxyChoice[];
    installs: AuthentikInstall[];
    zones?: DnsZones;
}) {
    const [adding, setAdding] = useState(false);
    const add = (
        <Button type="button" icon="add" onClick={() => setAdding(true)}>
            Add outside route
        </Button>
    );

    return (
        <AppLayout title="Hosts">
            <PageHeader
                icon="hosts"
                title="Hosts"
                description="Every name your proxies answer, and who can reach it. Services get theirs on their own page, under Domains."
                actions={proxies.length > 0 && hosts.length > 0 && add}
            />
            <SectionNav section="network" label="Network" />
            <HostList
                hosts={hosts}
                zones={zones}
                installs={installs}
                proxies={proxies}
                empty={
                    proxies.length === 0 ? (
                        <EmptyState icon="hosts" title="No hosts yet">
                            <p className="mb-4">Hosts are served by a proxy, and there is none yet.</p>
                            <Button href="/proxies">Go to Proxies</Button>
                        </EmptyState>
                    ) : (
                        <EmptyState icon="hosts" title="No hosts yet">
                            <p className="mb-4">
                                Add a domain on a service&apos;s page, or an outside route to something the hub
                                didn&apos;t deploy.
                            </p>
                            {add}
                        </EmptyState>
                    )
                }
            />
            <OutsideRouteDialog proxies={proxies} open={adding} onClose={() => setAdding(false)} />
        </AppLayout>
    );
}
