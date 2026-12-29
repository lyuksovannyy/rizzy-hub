import { useEffect, useState } from 'react';

import { cleaned, problemWith } from '@/components/network/hostnames';
import type { HostnameOptions, NamedService } from '@/components/network/hostnames';
import type { Host, Protocol } from '@/components/network/hosts';
import { settlePort } from '@/components/network/ports';
import { getJson } from '@/lib/http';
import { POLL_HEADER } from '@/lib/unlock';
import type { PortCheck } from '@/types/ports';

/** Typing stops this long before the hub is asked. */
const PAUSE = 500;

interface Asked {
    /** As typed, like everything here. */
    port: string;
    protocol: Protocol;
    publicPort: string;
    /** Of a new domain. */
    hostname: string;
    /** What the service publishes and which names it may have; null until the hub has said so. */
    options: HostnameOptions | null;
    /** The domain that is edited. */
    host?: Host;
}

/** What each finding is about, as the hub is asked for it. Null while there is no port to ask about. */
function questions(service: NamedService, { port, protocol, publicPort, hostname, options, host }: Asked) {
    const settled = settlePort(port, options?.ports ?? [], protocol);
    if (!settled || settled.contradicts) return null;
    // The half in the container is the service's own, and nobody else can have it.
    const about = new URLSearchParams({ port: settled.pair.split(':')[0], protocol });
    if (host) about.set('domain', host.uuid);

    const aboutPublic = new URLSearchParams(about);
    if (protocol !== 'http') {
        if (publicPort.trim()) aboutPublic.set('public_port', publicPort.trim());
        // One that has only begun would be judged on the proxy of another reach.
        const isFinished = options && !problemWith(hostname, options, service, { protocol, finished: true });
        if (!host && isFinished && cleaned(hostname)) aboutPublic.set('hostname', cleaned(hostname));
    }

    return { port: about.toString(), publicPort: aboutPublic.toString() };
}

/**
 * What the hub has against the typed ports, asked for once typing pauses. Each of the two goes as soon as
 * what it was about changes, and only then. Without an answer there is none: the hub still checks on save.
 */
export function usePortCheck(service: NamedService, asked: Asked): PortCheck & { public_asked?: string } {
    const about = questions(service, asked);
    const [answer, setAnswer] = useState<(PortCheck & { port: string; publicPort: string }) | null>(null);
    const url = `/services/${service.uuid}/port-checks`;
    const port = about?.port;
    const publicPort = about?.publicPort;
    const isAnswered = answer !== null && answer.publicPort === publicPort;

    useEffect(() => {
        if (port === undefined || publicPort === undefined || isAnswered) return;
        let current = true;
        const wait = setTimeout(() => {
            getJson<PortCheck>(`${url}?${publicPort}`, { [POLL_HEADER]: '1' })
                .then((check) => current && setAnswer({ ...check, port, publicPort }))
                .catch(() => {});
        }, PAUSE);
        return () => {
            current = false;
            clearTimeout(wait);
        };
    }, [url, port, publicPort, isAnswered]);

    return {
        finding: answer && answer.port === port ? answer.finding : null,
        public_finding: isAnswered ? answer.public_finding : null,
        /** What the public port is asked about: another one, and what was said of it is about something else. */
        public_asked: publicPort,
    };
}
