import type { Host, Protocol } from '@/components/network/hosts';
import { reachFor } from '@/lib/reach';
import type { Reach } from '@/lib/reach';

/** A domain whose DNS account is connected. */
export interface AddedDomain {
    name: string;
    cloudflare: boolean;
    /** It uses the account's name servers. */
    active: boolean;
    /** From the last time its account answered, because it doesn't now. */
    remembered: boolean;
}

/** `GET /hostnames`: what a host name field offers and refuses. */
export interface HostnameOptions {
    domains: AddedDomain[];
    unread: { account: string; remembered: boolean; /** Its token is no good any more. */ refused: boolean }[];
    /** Names somebody has. Without a protocol it is the .internal name kept for a service that no proxy serves yet. */
    claims: { hostname: string; protocol: Protocol | null; holder: string; service: string | null }[];
    /** Whether a DNS server of the hub is on. */
    local_dns: boolean;
    /** Which proxy would serve a name of each reach; null when no machine was asked for. */
    serving: Record<Reach, { server?: string; on_lan?: boolean; problem?: string }> | null;
    /** What the service publishes, like `8080:80`, `53:53/udp`, or `127.0.0.1:8080:80` where no proxy reaches it. */
    ports: string[];
    /** The domain being edited has no DNS record yet, and saving it makes one. */
    lacks_record: boolean;
}

/** What a name is for. Without a UUID it is something that has no names yet. */
export interface NamedService {
    uuid: string | null;
    name: string;
    internal_host: string | null;
}

export interface NameRules {
    protocol?: Protocol;
    /** Whether an .internal name can be chosen. */
    internal?: boolean;
    /** Outside routes may use a domain whose DNS is kept elsewhere. */
    anyDomain?: boolean;
    /** Nobody is typing any more, so an ending that has only begun is a wrong one. */
    finished?: boolean;
}

export interface Suggestion {
    hostname: string;
    reach: Reach;
    /** Who else has it. */
    holder: string | null;
    /** This service has it already. */
    own: boolean;
    /** It can't be picked. */
    taken: boolean;
}

/** Endings people type out of habit. A name under none of the added domains loses one before others are offered. */
const publicEndings = ['com', 'net', 'org', 'io', 'dev', 'app', 'de', 'eu', 'me', 'co', 'info', 'ru', 'uk', 'xyz'];
const withoutPublicEnding = (name: string) => {
    const [ending, ...rest] = name.split('.').reverse();
    return rest.length > 0 && publicEndings.includes(ending) ? rest.reverse().join('.') : name;
};

const localEndings = ['lan', 'home', 'internal'];

/** As the hub keeps a name. */
export const cleaned = (typed: string) => typed.trim().replace(/\.+$/, '').toLowerCase();

/** What Podman and Docker call the machine itself inside a container. */
const engineEndings = ['containers.internal', 'docker.internal'];

const isUnder = (hostname: string, domain: string) => hostname === domain || hostname.endsWith(`.${domain}`);

/** The longest added domain that holds a name. */
export function domainFor(hostname: string, domains: AddedDomain[]): AddedDomain | null {
    const name = cleaned(hostname);
    return domains
        .filter((domain) => isUnder(name, domain.name))
        .reduce<AddedDomain | null>(
            (best, domain) => (best && best.name.length >= domain.name.length ? best : domain),
            null,
        );
}

/** A service's name as the first label of a host name; empty when nothing of it can stand there. */
export function labelFor(name: string): string {
    return name
        .normalize('NFKD')
        .replace(/\p{M}/gu, '')
        .toLowerCase()
        .replace(/[^a-z0-9]+/g, '-')
        .slice(0, 40)
        .replace(/^-+|-+$/g, '');
}

const isLabel = (label: string) => /^(?!-)[a-z0-9-]{1,63}(?<!-)$/.test(label);
const isHostname = (name: string) => name.length <= 253 && name.includes('.') && name.split('.').every(isLabel);

/** `web.li` with the ending `linky.you` is `web.linky.you`; null when the text doesn't stop inside that ending. */
function completed(typed: string, ending: string): string | null {
    for (let dot = typed.indexOf('.'); dot !== -1; dot = typed.indexOf('.', dot + 1)) {
        const tail = typed.slice(dot + 1);
        if (tail !== ending && ending.startsWith(tail)) return `${typed.slice(0, dot)}.${ending}`;
    }
    return null;
}

/**
 * The names to offer for what is typed so far: finished where an ending has begun, else with every
 * ending there is. Those under added domains come first, all of them: the list scrolls.
 */
export function suggest(
    typed: string,
    options: HostnameOptions,
    service: NamedService,
    rules: NameRules = {},
): Suggestion[] {
    const { protocol = 'http', internal = true, anyDomain = false } = rules;
    const domains = options.domains.map(({ name }) => name);
    const endings = [...domains, ...localEndings.filter((ending) => internal || ending !== 'internal')];
    const label = labelFor(service.name);
    let text = typed.trim().toLowerCase();
    // ".lan" is an ending without a name before it, so it gets the service's.
    if (text.startsWith('.')) text = label + text;

    let names: string[];
    if (text === '') {
        names = [...domains, ...(label ? endings.map((ending) => `${label}.${ending}`) : [])];
        if (internal && service.internal_host) names.push(service.internal_host);
    } else {
        const whole = endings.some((ending) => isUnder(text, ending)) && !localEndings.includes(text);
        const begun = endings.flatMap((ending) => completed(text, ending) ?? []);
        const bare = domains.filter((domain) => domain !== text && domain.startsWith(text));
        names = [
            ...(whole ? [text] : []),
            ...bare,
            ...begun,
            ...(whole || begun.length > 0
                ? []
                : endings.map((ending) => `${anyDomain ? text : withoutPublicEnding(text)}.${ending}`)),
        ];
    }

    const free = (name: string) => isHostname(name) && !engineEndings.some((ending) => isUnder(name, ending));
    const offered = [...new Set(names)].filter(free).map((hostname): Suggestion => {
        const claims = options.claims.filter((claim) => claim.hostname === hostname);
        const own = claims.filter(
            (claim) => claim.service !== null && claim.service === service.uuid && claim.protocol,
        );
        const other = claims.find((claim) => claim.service === null || claim.service !== service.uuid);
        return {
            hostname,
            reach: reachFor(hostname) ?? 'public',
            holder: other?.holder ?? null,
            own: own.length > 0,
            taken: isHeld(other, anyDomain) || (protocol === 'http' && own.some((claim) => claim.protocol === 'http')),
        };
    });
    const isPublic = ({ reach }: Suggestion) => reach === 'public';

    return [...offered.filter(isPublic), ...offered.filter((name) => !isPublic(name))];
}

/** One place outside may answer on several ports of one name, and only the hub knows if it is the same place. */
const isHeld = (other: HostnameOptions['claims'][number] | undefined, outside: boolean) =>
    other !== undefined && !(outside && other.service === null);

/**
 * Whether there is nothing to say against the text yet: it stops inside an ending or before one, or its
 * last label is no public ending, so the list offers the whole of it with every ending there is.
 */
function isBegun(name: string, typed: string, endings: string[]): boolean {
    return (
        withoutPublicEnding(name) === name ||
        typed.trim().endsWith('.') ||
        endings.some((ending) => completed(name, ending))
    );
}

/** Why the hub would refuse a name, in its own words; null for one that is fine or, unless `finished`, only begun. */
export function problemWith(
    typed: string,
    options: HostnameOptions,
    service: NamedService,
    rules: NameRules = {},
): string | null {
    const { protocol = 'http', internal = true, anyDomain = false, finished = false } = rules;
    const name = cleaned(typed);
    if (name === '') return null;
    if (!name.split('.').every(isLabel))
        return 'Use letters, digits and dashes, with dots between them, like web.example.com.';

    if (engineEndings.some((ending) => isUnder(name, ending))) {
        return `${name} means the machine itself to Podman and Docker. Use another name.`;
    }
    const claims = options.claims.filter((claim) => claim.hostname === name);
    const other = claims.find((claim) => claim.service === null || claim.service !== service.uuid);
    if (other && isHeld(other, anyDomain)) {
        return `${other.holder.charAt(0).toUpperCase()}${other.holder.slice(1)} already uses ${name}.`;
    }
    if (protocol === 'http' && claims.some((claim) => claim.service === service.uuid && claim.protocol === 'http')) {
        return `${name} already answers on HTTPS.`;
    }

    const domains = options.domains.map((domain) => domain.name);
    const local = `a name ending in .lan${internal ? ', .home or .internal' : ' or .home'}`;
    if (name.endsWith('.home.arpa'))
        return 'Use .lan or .home for names on the home network, or a real domain for the internet.';
    if (!internal && name.endsWith('.internal')) return `The hub gives out the .internal name itself. Use ${local}.`;
    if (finished && !name.includes('.')) return `${name} has no ending yet. Pick one from the list, or type it.`;
    const allowed = [...domains, ...localEndings];
    if (anyDomain || allowed.some((ending) => isUnder(name, ending) && !localEndings.includes(name))) return null;
    if (!finished && isBegun(name, typed, allowed)) return null;

    const silent = options.unread.find((account) => !account.remembered);
    if (silent?.refused) {
        return `Could not check ${name}: ${silent.account} refused the hub's token. Connect it again with a new one under Public DNS in Network.`;
    }
    if (silent) return `Could not check ${name}: ${silent.account} did not answer. Try again.`;
    if (domains.length === 0) {
        return `No domain is added yet. Connect its DNS account under Public DNS in Network, or use ${local}.`;
    }
    const known = domains.length > 3 ? `${domains.slice(0, 3).join(', ')} or another of them` : domains.join(', ');
    return `${name} is not under a domain you added. Use ${known}, or ${local}.`;
}

/** Whether Cloudflare can stand in front of a name; null where it has nothing to do with it. */
export type CloudflareState = null | { state: 'ready' } | { state: 'blocked'; reason: string };

export function cloudflareFor(
    hostname: string,
    protocol: Protocol,
    options: HostnameOptions | null,
    host?: Pick<Host, 'records'>,
): CloudflareState {
    if (reachFor(hostname) !== 'public') return null;
    const domain = domainFor(hostname, options?.domains ?? []);
    if (!domain?.cloudflare) return null;

    const blocked = (reason: string) => ({ state: 'blocked', reason }) as const;
    if (protocol !== 'http') return blocked('Cloudflare carries only web traffic, not raw ports.');
    if (domain.remembered) {
        const unread = options?.unread ?? [];
        const silent = unread.map(({ account }) => account).join(' and ') || 'Its DNS account';
        const does =
            unread.length > 0 && unread.every(({ refused }) => refused) ? 'refuses the hub’s token' : 'does not answer';
        return blocked(`${silent} ${does}, so Cloudflare can’t be set now.`);
    }
    if (host && host.records.length === 0 && !options?.lacks_record) {
        return blocked('You keep this name’s DNS record yourself: change it at Cloudflare.');
    }
    if (!domain.active) return blocked(`${domain.name} doesn’t use Cloudflare’s name servers yet.`);
    return { state: 'ready' };
}

/** Cloudflare's free certificate covers a domain and one level below it. This is the domain when a name lies deeper. */
export function beyondCertificate(hostname: string, domains: AddedDomain[]): string | null {
    const domain = domainFor(hostname, domains);
    if (!domain || cleaned(hostname) === domain.name) return null;
    return cleaned(hostname)
        .slice(0, -(domain.name.length + 1))
        .includes('.')
        ? domain.name
        : null;
}
