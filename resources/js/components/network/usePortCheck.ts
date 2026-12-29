import { useEffect, useState } from 'react';

import { cleaned, problemWith } from '@/components/network/hostnames';
import type { HostnameOptions, NamedService } from '@/components/network/hostnames';
import type { Host, Protocol } from '@/components/network/hosts';
import { settlePort } from '@/components/network/ports';
import { getJson } from '@/lib/http';
import { POLL_HEADER } from '@/lib/unlock';
import type { PortCheck, PortFinding } from '@/types/ports';

/** Typing stops this long before the hub is asked. */
const PAUSE = 500;

/** Whom an outside route belongs to. It has no names yet and lends none. */
export const NOBODY: NamedService = { uuid: null, name: '', internal_host: null };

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

/** What the hub says to `url`, asked for once typing pauses, and what it was asked about. */
function useAnswer<T, A>(url: string | undefined, about: A) {
    const [answer, setAnswer] = useState<{ url: string; about: A; said: T } | null>(null);
    const isAnswered = answer !== null && answer.url === url;

    useEffect(() => {
        if (url === undefined || isAnswered) return;
        let current = true;
        const wait = setTimeout(() => {
            getJson<T>(url, { [POLL_HEADER]: '1' })
                .then((said) => current && setAnswer({ url, about, said }))
                .catch(() => {});
        }, PAUSE);
        return () => {
            current = false;
            clearTimeout(wait);
        };
        // `about` is told by the address.
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [url, isAnswered]);

    return { answer, isAnswered };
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
    const url = about && `/services/${service.uuid}/port-checks?${about.publicPort}`;
    const { answer, isAnswered } = useAnswer<PortCheck, string | undefined>(url ?? undefined, about?.port);

    return {
        finding: about && answer?.about === about.port ? answer.said.finding : null,
        public_finding: isAnswered && answer ? answer.said.public_finding : null,
        /** What the public port is asked about: another one, and what was said of it is about something else. */
        public_asked: about?.publicPort,
    };
}

/** The same for the public port of an outside route. `proxy` is the one that opens it. */
export function useOutsidePortCheck(
    proxy: string,
    asked: Pick<Asked, 'protocol' | 'publicPort' | 'hostname' | 'options' | 'host'> & { target: string },
): { public_finding: PortFinding | null; public_asked?: string } {
    const { protocol, publicPort, hostname, options, host } = asked;
    const target = asked.target.trim();
    const about = new URLSearchParams({ protocol, target });
    if (publicPort.trim()) about.set('public_port', publicPort.trim());
    if (host) about.set('domain', host.uuid);
    else about.set('hostname', cleaned(hostname));
    // Without a whole name nobody knows where the port would be opened.
    const rules = { protocol, anyDomain: true, finished: true };
    const isNamed = host || (cleaned(hostname) && options && !problemWith(hostname, options, NOBODY, rules));
    const isAsked = proxy && protocol !== 'http' && target && isNamed;
    const url = isAsked ? `/proxies/${proxy}/port-checks?${about}` : undefined;
    const { answer, isAnswered } = useAnswer<Pick<PortCheck, 'public_finding'>, null>(url, null);

    return {
        public_finding: isAnswered && answer ? answer.said.public_finding : null,
        public_asked: about.toString(),
    };
}
