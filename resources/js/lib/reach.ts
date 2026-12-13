export type Reach = 'public' | 'lan' | 'internal';

/** Mirrors `proxies::scope_for`: .lan and .home stay on the home network, the rest is internet. */
export function reachFor(hostname: string): Reach | null {
    const name = hostname.trim().toLowerCase().replace(/\.$/, '');
    if (!name.includes('.')) return null;
    if (name.endsWith('.internal')) return 'internal';
    return name.endsWith('.lan') || name.endsWith('.home') ? 'lan' : 'public';
}

export const reachLabel: Record<Reach, string> = {
    public: 'Internet',
    lan: 'LAN only',
    internal: 'WireGuard only',
};
