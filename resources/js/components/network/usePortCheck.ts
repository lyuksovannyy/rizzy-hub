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

/**
 * What the hub says to `url`, asked for once typing pauses. It stays while it is about the same thing, and
 * one that typing left behind is gone for good: it would flash by whenever the same digits came again.
 */
function useAnswer<T>(url: string | undefined, about?: string) {
    const [kept, setAnswer] = useState<{ url: string | null; about?: string; said: T } | null>(null);
    let answer = kept;
    if (kept && kept.about !== about) answer = null;
    else if (kept?.url && kept.url !== url) answer = { ...kept, url: null };
    if (answer !== kept) setAnswer(answer);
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

/** A port as it is typed: a whole number, or nothing the hub could judge. */
const isPort = (typed: string) => /^\d{1,5}$/.test(typed) && Number(typed) >= 1 && Number(typed) <= 65535;

/** Who opens the public port. Another one, and what was said of the port is about something else. */
const placeOf = ({ protocol, hostname }: Pick<Asked, 'protocol' | 'hostname'>, proxy = '') =>
    [proxy, protocol, cleaned(hostname)].join(' ');

/** What each finding is about, as the hub is asked for it. Null while there is no port to ask about. */
function questions(service: NamedService, { port, protocol, publicPort, hostname, options, host }: Asked) {
    const settled = settlePort(port, options?.ports ?? [], protocol);
    if (!settled || settled.contradicts) return null;
    // The half in the container is the service's own, and nobody else can have it.
    const about = new URLSearchParams({ port: settled.pair.split(':')[0], protocol });
    if (host) about.set('domain', host.uuid);

    const aboutPublic = new URLSearchParams(about);
    const typed = publicPort.trim();
    const isJudged = protocol !== 'http' && (!typed || isPort(typed));
    if (isJudged) {
        if (typed) aboutPublic.set('public_port', typed);
        // One that has only begun would be judged on the proxy of another reach.
        const isFinished = options && !problemWith(hostname, options, service, { protocol, finished: true });
        if (!host && isFinished && cleaned(hostname)) aboutPublic.set('hostname', cleaned(hostname));
    }

    return { port: about.toString(), publicPort: aboutPublic.toString(), isJudged };
}

/** What the refusal of a public port stands on, for `PublicPortField`. */
export interface PublicPortPlace {
    /** Who opens it. */
    place: string;
    /** The port it leads to, which an empty one means. */
    leads_to: string;
}

/**
 * What the hub has against the typed ports, asked for once typing pauses. Each of the two goes as soon as
 * what it was about changes, and only then. Without an answer there is none: the hub still checks on save.
 */
export function usePortCheck(
    service: NamedService,
    asked: Asked,
): PortCheck & {
    /** Whether the hub has answered about the service port as it stands. */
    is_checked: boolean;
    public_about: PublicPortPlace;
} {
    const about = questions(service, asked);
    const url = about && `/services/${service.uuid}/port-checks?${about.publicPort}`;
    const { answer, isAnswered } = useAnswer<PortCheck>(url ?? undefined, about?.port);

    return {
        finding: answer?.said.finding ?? null,
        is_checked: answer !== null,
        public_finding: isAnswered && about?.isJudged ? (answer?.said.public_finding ?? null) : null,
        // The half in the container is filled in when the field is left, and says nothing new.
        public_about: { place: placeOf(asked), leads_to: asked.port.split(':')[0].trim() },
    };
}

/** The same for the public port of an outside route. `proxy` is the one that opens it. */
export function useOutsidePortCheck(
    proxy: string,
    asked: Pick<Asked, 'protocol' | 'publicPort' | 'hostname' | 'options' | 'host'> & { target: string },
): { public_finding: PortFinding | null; public_about: PublicPortPlace } {
    const { protocol, publicPort, hostname, options, host } = asked;
    const target = asked.target.trim();
    const typed = publicPort.trim();
    const about = new URLSearchParams({ protocol, target });
    if (typed) about.set('public_port', typed);
    // A typed one can be judged before there is a target, an empty one is the target's.
    const isWhole = typed ? isPort(typed) : target;
    if (host) about.set('domain', host.uuid);
    else about.set('hostname', cleaned(hostname));
    // Without a whole name nobody knows where the port would be opened.
    const rules = { protocol, anyDomain: true, finished: true };
    const isNamed = host || (cleaned(hostname) && options && !problemWith(hostname, options, NOBODY, rules));
    const isAsked = proxy && protocol !== 'http' && isWhole && isNamed;
    const url = isAsked ? `/proxies/${proxy}/port-checks?${about}` : undefined;
    const { answer, isAnswered } = useAnswer<Pick<PortCheck, 'public_finding'>>(url);

    return {
        public_finding: isAnswered ? (answer?.said.public_finding ?? null) : null,
        public_about: { place: placeOf(asked, proxy), leads_to: target },
    };
}
