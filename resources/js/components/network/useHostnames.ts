import { useEffect, useState } from 'react';

import type { HostnameOptions } from '@/components/network/hostnames';
import { getJson } from '@/lib/http';

/**
 * What a host name field may offer, asked for when its form opens. `server` (`local` or a UUID) adds
 * who would serve a name of something on that machine, `service` what it publishes. While another
 * machine is being asked about, the last answer stays. Nothing is asked while `open` is false.
 */
export function useHostnames(server: string | null, service: string | null, open = true) {
    const [options, setOptions] = useState<HostnameOptions | null>(null);
    const [failed, setFailed] = useState(false);

    useEffect(() => {
        if (!open) return;
        let current = true;
        const query = new URLSearchParams();
        if (server) query.set('server', server);
        if (service) query.set('service', service);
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
    }, [server, service, open]);

    return { options, failed };
}
