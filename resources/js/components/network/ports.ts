import type { Host, Protocol } from '@/components/network/hosts';

interface Published {
    /** The only address it is published on, when no proxy reaches it there. */
    elsewhere: string | null;
    host: number;
    container: number;
    /** How many follow the first one. */
    more: number;
    udp: boolean;
}

/** Reads what the hub sends: `8080:80`, `53:53/udp`, `9000-9002:7000-7002`, `127.0.0.1:8080:80`. */
function parse(entry: string): Published | null {
    const found = /^(?:(.+):)?(\d+)(?:-(\d+))?:(\d+)(?:-\d+)?(\/udp)?$/.exec(entry);
    if (!found) return null;
    const host = Number(found[2]);
    return {
        elsewhere: found[1] ?? null,
        host,
        container: Number(found[4]),
        more: Number(found[3] ?? host) - host,
        udp: Boolean(found[5]),
    };
}

const publishedFor = (ports: string[], protocol: Protocol) =>
    ports.flatMap((entry) => parse(entry) ?? []).filter(({ udp }) => udp === (protocol === 'udp'));

/** The single ports a domain of this type can lead to, as the field writes them. */
export const offeredPorts = (ports: string[], protocol: Protocol) =>
    publishedFor(ports, protocol)
        .filter(({ more, elsewhere }) => more === 0 && !elsewhere)
        .map(({ host, container }) => `${host}:${container}`);

/** The offered pairs that what is typed may still become. A pair typed to its end needs no list. */
export function continuing(typed: string, offered: string[]): string[] {
    const found = offered.filter((pair) => pair.includes(typed.replace(/\s/g, '')));

    return found.length === 1 && found[0] === typed ? [] : found;
}

/**
 * The full pair for what is typed, as the hub settles it: one number means the pair the Compose file
 * publishes on it, or both sides of a new one. Null when it isn't a port.
 */
export function settlePort(typed: string, ports: string[], protocol: Protocol) {
    const found = /^\s*(\d{1,5})\s*(?::\s*(\d{1,5})\s*)?$/.exec(typed);
    if (!found) return null;
    const host = Number(found[1]);
    const inside = found[2] === undefined ? null : Number(found[2]);
    if ([host, inside ?? 1].some((port) => port < 1 || port > 65535)) return null;

    const published = publishedFor(ports, protocol).find(
        (entry) => host >= entry.host && host <= entry.host + entry.more,
    );
    const real = published && published.container + host - published.host;
    const container = inside ?? real ?? host;
    return {
        pair: `${host}:${container}`,
        /** The pair the file has instead. */
        contradicts: real !== undefined && real !== container ? `${host}:${real}` : null,
        isPublished: real !== undefined,
        /** The address the file publishes it on, when no proxy reaches it there. */
        elsewhere: published?.elsewhere ?? null,
    };
}

/** The port of a service's host as a pair; one number while nobody knows the container's. */
export const pairOf = ({ port, container_port }: Pick<Host, 'port' | 'container_port'>) =>
    container_port ? `${port}:${container_port}` : String(port);
