export type Reach = 'public' | 'lan' | 'internal';

/** Mirrors `proxies::scope_for`: .lan and .home stay on the home network, the rest is internet. */
export function reachFor(hostname: string): Reach | null {
    const name = hostname.trim().toLowerCase().replace(/\.$/, '');
    if (!name.includes('.')) return null;
    if (name.endsWith('.internal')) return 'internal';
    return name.endsWith('.lan') || name.endsWith('.home') ? 'lan' : 'public';
}

/** For headings and filters. */
export const reachLabel: Record<Reach, string> = {
    public: 'Internet',
    lan: 'Local network',
    internal: 'Inside WireGuard',
};

/**
 * Who can open a name, said under it. `onLan` is the hub's `on_lan`: whether one of its DNS servers
 * can answer a .lan or .home name with an address a device on the local network reaches.
 */
export function reachSentence(reach: Reach, onLan = true): string {
    if (reach === 'public') return 'Available on the internet';
    if (reach === 'internal') return 'Only inside WireGuard: the servers of this hub';
    return onLan
        ? 'Available on your local network and inside WireGuard'
        : 'Only inside WireGuard: no DNS server of the hub is on your local network';
}
