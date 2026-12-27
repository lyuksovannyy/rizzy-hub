import { postJson } from '@/lib/http';
import { POLL_HEADER } from '@/lib/unlock';

/**
 * Unsaved Compose files and environments, kept in this browser. Both can hold passwords, so the hub
 * seals a text before it is stored and only an unlocked session gets it back.
 */

const PREFIX = 'rizzy:text-draft:v1:';
const LASTS = 14 * 24 * 60 * 60 * 1000;
/** Typing stops this long before a text is sealed, and a hub that is locked or away is asked again. */
const PAUSE = 1000;
const AGAIN = 10_000;

export interface DraftContent {
    service: string;
    /** The Compose file's path in the repository; empty for one written by hand. */
    path?: string | null;
    compose?: string | null;
    compose_opened?: string | null;
    env?: string | null;
    env_opened?: string | null;
}

export interface Draft {
    content: DraftContent;
    /** When it was last typed into. */
    at: string;
}

interface Sealed {
    sealed: string;
    at: string;
}

const ofService = (account: number, service: string) => `${PREFIX}${account}:${service}:`;
export const composeKey = (account: number, service: string, path: string) =>
    `${ofService(account, service)}compose:${path}`;
export const envKey = (account: number, service: string) => `${ofService(account, service)}env`;

/** Texts that are not sealed yet. They outlive the page they were typed on, but not the tab. */
const waiting = new Map<string, Draft>();
const timers = new Map<string, ReturnType<typeof setTimeout>>();

/** Keeps a text as the draft `key`, at once for this tab and soon for this browser. */
export function keepDraft(key: string, content: DraftContent, at = new Date().toISOString()) {
    waiting.set(key, { content, at });
    sealIn(PAUSE, key);
}

export function dropDraft(key: string) {
    clearTimeout(timers.get(key));
    timers.delete(key);
    waiting.delete(key);
    remove(key);
}

function sealIn(delay: number, key: string) {
    clearTimeout(timers.get(key));
    timers.set(
        key,
        setTimeout(() => void seal(key), delay),
    );
}

async function seal(key: string) {
    const draft = waiting.get(key);
    if (!draft) return;
    try {
        const { content, at } = draft;
        const { sealed } = await postJson<{ sealed: string }>(pathOf(content.service), { content }, UNATTENDED);
        // Typed into, saved or discarded meanwhile.
        if (waiting.get(key) !== draft) return;
        window.localStorage.setItem(key, JSON.stringify({ sealed, at } satisfies Sealed));
        waiting.delete(key);
        timers.delete(key);
    } catch {
        if (waiting.get(key) === draft) sealIn(AGAIN, key);
    }
}

const pathOf = (service: string) => `/services/${service}/text-drafts`;
const UNATTENDED = { [POLL_HEADER]: '1' };

/** Whether `key` has a draft that `openDraft` has to ask the hub for. */
export const isKept = (key: string) => waiting.has(key) || read(key) !== null;

/** The draft of `key`, `lost` for one that will never open again, or null. Throws while the hub can't be asked. */
export async function openDraft(service: string, key: string): Promise<Draft | 'lost' | null> {
    const typed = waiting.get(key);
    if (typed) return typed;
    const stored = read(key);
    if (!stored) return null;

    const { content } = await postJson<{ content?: DraftContent }>(
        pathOf(service),
        { sealed: stored.sealed },
        UNATTENDED,
    );
    if (content) return { content, at: stored.at };
    remove(key);

    return 'lost';
}

/** The newest Compose draft of a service that belongs to another file than `path`. */
export function otherDraft(account: number, service: string, path: string): { path: string; at: string } | null {
    const all = composeKey(account, service, '');
    const others = keysOf(all)
        .filter((key) => key !== all + path)
        .map((key) => ({ path: key.slice(all.length), at: waiting.get(key)?.at ?? read(key)?.at ?? '' }));

    return others.sort((a, b) => b.at.localeCompare(a.at))[0] ?? null;
}

/** Whether this browser holds an unsaved text of a service. */
export const hasDraft = (account: number, service: string) => keysOf(ofService(account, service)).length > 0;

/** At logout. */
export function forgetDrafts(account: number) {
    keysOf(`${PREFIX}${account}:`).forEach(dropDraft);
}

export function dropOldDrafts(now = Date.now()) {
    for (const key of keysOf(PREFIX)) {
        const at = waiting.has(key) ? now : Date.parse(read(key)?.at ?? '');
        // Also one nobody can read the date of.
        if (!(now - at < LASTS)) remove(key);
    }
}

function keysOf(start: string): string[] {
    let stored: string[] = [];
    try {
        stored = Array.from({ length: window.localStorage.length }, (_, i) => window.localStorage.key(i) ?? '');
    } catch {
        // Without storage a draft lasts as long as the tab.
    }

    return [...new Set([...stored, ...waiting.keys()])].filter((key) => key.startsWith(start));
}

function read(key: string): Sealed | null {
    try {
        const stored = JSON.parse(window.localStorage.getItem(key) ?? 'null') as Partial<Sealed> | null;

        return stored?.sealed && stored.at ? { sealed: stored.sealed, at: stored.at } : null;
    } catch {
        return null;
    }
}

function remove(key: string) {
    try {
        window.localStorage.removeItem(key);
    } catch {
        // There was none.
    }
}
