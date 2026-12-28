import { useState } from 'react';

import { DomainForm } from '@/components/network/DomainForm';
import type { Host, ProxyChoice } from '@/components/network/hosts';
import { protocolLabel } from '@/components/network/hosts';
import { ADD_MIDDLEWARE } from '@/components/network/MiddlewareFields';
import { OutsideRouteForm } from '@/components/network/OutsideRouteDialog';
import Dialog from '@/components/ui/Dialog';

/** Changes where a host leads and who serves it, while it goes on answering. */
export default function EditHostDialog({
    host,
    open,
    proxies,
    onClose,
}: {
    /** Stays while the dialog closes, so its title doesn't go first. */
    host: Host | null;
    open: boolean;
    proxies: ProxyChoice[];
    onClose: () => void;
}) {
    const [creating, setCreating] = useState(false);
    if (!host) return null;

    return (
        <Dialog
            open={open}
            onClose={onClose}
            title={creating ? ADD_MIDDLEWARE : `Edit ${host.hostname}`}
            description={
                creating
                    ? undefined
                    : host.managed
                      ? `${protocolLabel[host.protocol]}. The hub chose this name for the service, so it stays.`
                      : `${protocolLabel[host.protocol]}. For another name or type, add that one first, then remove this one.`
            }
        >
            {host.service ? (
                <DomainForm service={host.service} host={host} onCreating={setCreating} onClose={onClose} />
            ) : (
                <OutsideRouteForm host={host} proxies={proxies} onCreating={setCreating} onClose={onClose} />
            )}
        </Dialog>
    );
}
