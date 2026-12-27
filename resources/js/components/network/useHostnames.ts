import { useEffect, useState } from 'react';

import type { HostnameOptions } from '@/components/network/hostnames';
import type { Host } from '@/components/network/hosts';
import { getJson } from '@/lib/http';

/**
 * What a host name field may offer, asked for when its form opens. `server` (`local` or a UUID) adds
 * who would serve a name of something on that machine, `service` what it publishes, and a `host` that
 * is edited whether its DNS record is still to be made. While another machine is being asked about,
 * the last answer stays. Nothing is asked while `open` is false.
 */
export function useHostnames(
    server: string | null,
    service: string | null,
    { open = true, host }: { open?: boolean; host?: Host } = {},
) {
    const [options, setOptions] = useState<HostnameOptions | null>(null);
    const [failed, setFailed] = useState(false);
    const unrecorded = host?.scope === 'public' && host.records.length === 0 ? host.uuid : null;

    useEffect(() => {
        if (!open) return;
        let current = true;
        const query = new URLSearchParams();
        if (server) query.set('server', server);
        if (service) query.set('service', service);
        if (unrecorded) query.set('domain', unrecorded);
        getJson<HostnameOptions>(`/hostnames?${query}`)
            .then((answer) => {
                if (!current) return;
                setOptions(answer);
                setFailed(false);
            })
            .catch(() => current && setFailed(true));
        return () => {
            current = false;
        };
    }, [server, service, unrecorded, open]);

    return { options, failed };
}
