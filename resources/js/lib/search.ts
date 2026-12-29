import { useEffect, useState } from 'react';

import type { IconName } from '@/components/ui/Icon';
import { getJson } from '@/lib/http';
import type { Look } from '@/types/look';

/** Something in the hub that has a page. */
export interface Hit {
    title: string;
    /** What it is, and where when that tells two of a name apart: "Service · Website". */
    sub: string;
    href: string;
    icon: IconName;
    /** What it was called before: it answers to that as to its title. */
    former?: string;
    /** Other words people type for it. */
    also?: string;
    /** What its owner says it is for. */
    summary?: string;
    /** What a person chose for it; `icon` stands in for a missing one. */
    look?: Partial<Look>;
}

const page = (title: string, href: string, icon: IconName, also?: string, former?: string): Hit => ({
    title,
    sub: 'Page',
    href,
    icon,
    also,
    former,
});

export const pages: Hit[] = [
    page('Home', '/', 'home', 'startpage'),
    page('Projects', '/projects', 'projects'),
    page('Deployments', '/deployments', 'clock', 'history'),
    page('Supported services', '/apps', 'apps', 'install catalog', 'Apps'),
    page('Containers', '/containers', 'containers', 'docker podman'),
    page('Images', '/images', 'images'),
    page('Volumes', '/volumes', 'volumes'),
    page('Servers', '/servers', 'servers', 'machines'),
    page('Hosts', '/hosts', 'hosts', 'network domains routes'),
    page('Proxies', '/proxies', 'proxy', 'network'),
    page('Middlewares', '/middlewares', 'middlewares', 'network ip allow list password rate limit redirect headers'),
    page('Public DNS', '/domains', 'domains', 'network domains zones certificates'),
    page('Local DNS', '/local-dns', 'localDns', 'network'),
    page('Backups', '/backups', 'backups', 'recovery key'),
    page('S3 storage', '/s3', 's3', 'destinations'),
    page('Git accounts', '/git', 'git', 'github forgejo settings'),
    page('T3 Code', '/apps/t3code', 'ai', 'AI coding agents'),
    page('Single sign-on', '/sso', 'sso', 'sso authentik connections outposts'),
    page('Notifications', '/notifications', 'bell', 'alerts channels ntfy telegram discord webhook'),
    page('Settings', '/settings', 'settings', 'password passkeys sessions'),
    page('Accounts and sign-in', '/settings/accounts', 'settings', 'users providers oidc openid'),
    page('Appearance', '/appearance', 'grid', 'theme'),
    page('Maintenance', '/settings/maintenance', 'settings', 'cleanup prune old images automatic updates watchtower'),
];

/** The catalog, as `apps` in the shared props lists it. */
export const appHits = (apps: { key: string; name: string }[]): Hit[] =>
    apps.map((app) => ({ title: app.name, sub: 'App', href: `/apps/${app.key}`, icon: 'apps' }));

type Kind = 'service' | 'project' | 'database' | 'server' | 'host';

const kinds: Record<Kind, { label: string; icon: IconName }> = {
    service: { label: 'Service', icon: 'services' },
    project: { label: 'Project', icon: 'projects' },
    database: { label: 'Database', icon: 'databases' },
    server: { label: 'Server', icon: 'servers' },
    host: { label: 'Host', icon: 'hosts' },
};

/** How well a hit answers: -1 it is called that, 0 its name starts so, 1 a word of it does, 2 inside its name, 3 in what else is known of it. */
function rank(hit: Hit, text: string): number | null {
    const called = Math.min(rankName(hit.title, text), rankName(hit.former ?? '', text));
    if (called <= 2) return called;
    return holds(text, hit.title, hit.former, hit.sub, hit.also, hit.summary) ? 3 : null;
}

function rankName(called: string, text: string): number {
    const name = called.toLowerCase();
    if (name === text) return -1;
    if (name.startsWith(text)) return 0;
    if (name.split(/[\s.\-_/]+/).some((word) => word.startsWith(text))) return 1;
    return name.includes(text) ? 2 : Infinity;
}

/** Whether every word of `text` is somewhere in these. */
function holds(text: string, ...places: (string | undefined)[]): boolean {
    const known = places.join(' ').toLowerCase();
    return text.split(/\s+/).every((word) => known.includes(word));
}

/** The summary of a hit that nothing else on its line explains. */
export function summaryThatAnswers(hit: Hit, typed: string): string | null {
    const text = typed.trim().toLowerCase();
    return hit.summary && !holds(text, hit.title, hit.former, hit.sub, hit.also) ? hit.summary : null;
}

/**
 * The hits for what was typed, the best first and otherwise in the order given. `byName` leaves out
 * what only its kind, place or other words speak for.
 */
export function search<T extends Hit>(hits: T[], typed: string, most: number, byName = false): T[] {
    const text = typed.trim().toLowerCase();
    if (!text) return [];
    // T3 Code is a page and an app of one name and address: the better answer stands for both.
    const listed = new Set<string>();
    return hits
        .flatMap((hit) => {
            const found = rank(hit, text);
            return found === null || (byName && found > 2) ? [] : [{ hit, found }];
        })
        .sort((a, b) => a.found - b.found)
        .map(({ hit }) => hit)
        .filter(({ title, href }) => {
            const place = `${href} ${title}`;
            return !listed.has(place) && listed.add(place);
        })
        .slice(0, most);
}

interface NamedHit extends Partial<Look> {
    kind: Kind;
    title: string;
    place: string;
    href: string;
    summary?: string | null;
}

/** What the owner named, asked again each time a search opens: the last answer stands until then. */
let named: Hit[] = [];

export function useNamed(active: boolean): Hit[] {
    const [hits, setHits] = useState(named);

    useEffect(() => {
        if (!active) return;
        let here = true;
        getJson<{ hits: NamedHit[] }>('/search')
            .then((answer) => {
                named = answer.hits.map(({ kind, title, place, href, summary, ...look }) => ({
                    title,
                    sub: [kinds[kind].label, place].filter(Boolean).join(' · '),
                    href,
                    icon: kinds[kind].icon,
                    summary: summary ?? undefined,
                    look,
                }));
                if (here) setHits(named);
            })
            // The pages are still found; a hub that is away says so when one is opened.
            .catch(() => undefined);
        return () => {
            here = false;
        };
    }, [active]);

    return active ? hits : [];
}
