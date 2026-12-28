import { postJson } from '@/lib/http';
import { POLL_HEADER } from '@/lib/unlock';
import type { GitSource } from '@/types';

/**
 * Unsaved Compose files and environments, kept in this browser. Both can hold passwords, so the hub
 * seals a text before it is stored and only an unlocked session gets it back.
 */

const PREFIX = 'rizzy:text-draft:v1:';
/** Written at logout, so that other tabs let go of their drafts instead of keeping them again. */
const FORGOTTEN = 'rizzy:text-drafts-forgotten:v1:';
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
/** `source` is what `sourceOf` says of the file. */
export const composeKey = (account: number, service: string, source: string) =>
    `${ofService(account, service)}compose:${source}`;
export const envKey = (account: number, service: string) => `${ofService(account, service)}env`;

/** Which Compose file a draft is of: empty for the one written by hand. Most repositories call theirs the same. */
export const sourceOf = (git: Pick<GitSource, 'provider' | 'repository' | 'url' | 'branch' | 'compose_path'> | null) =>
    git ? JSON.stringify([git.provider?.uuid ?? '', git.url ?? git.repository, git.branch, git.compose_path]) : '';

/** The file and the repository in a source, for people to read. */
export function namesOf(source: string): { path: string; repository: string; branch: string } {
    try {
        const [, repository, branch, path] = JSON.parse(source) as string[];

        return { path, repository, branch };
    } catch {
        // By hand, or from when only the path was kept.
        return { path: source, repository: '', branch: '' };
    }
}

/** Texts that are not sealed yet. They outlive the page they were typed on, but not the tab. */
const waiting = new Map<string, Draft>();
const timers = new Map<string, ReturnType<typeof setTimeout>>();

/** Why a text is still waiting after the hub was asked: no answer, or another tab's draft is in its place. */
export type Trouble = 'unanswered' | 'elsewhere';
const troubles = new Map<string, Trouble>();

/** What this tab stored or opened. Any other draft is another tab's: never written over, never taken away. */
const mine = new Map<string, { sealed: string; draft: Draft; typed: boolean }>();
/** The keys whose texts are on the page now. */
const shown = new Set<string>();
const listeners = new Set<() => void>();

const askFirst = (event: BeforeUnloadEvent) => event.preventDefault();

function changed() {
    // Asks before the tab closes or loads another page, for as long as only its memory has a text.
    if (hasUnsealed()) window.addEventListener('beforeunload', askFirst);
    else window.removeEventListener('beforeunload', askFirst);
    listeners.forEach((listener) => listener());
}

export const hasUnsealed = () => waiting.size > 0;

export const troubleOf = (key: string): Trouble | null => troubles.get(key) ?? null;

export function onTrouble(listener: () => void) {
    listeners.add(listener);

    return () => void listeners.delete(listener);
}

/** While its text is on the page, a draft that another tab removes is stored again. */
export function showDraft(key: string) {
    shown.add(key);

    return () => void shown.delete(key);
}

/** Keeps a text as the draft `key`, at once for this tab and soon for this browser. `typed`: somebody just did. */
export function keepDraft(key: string, content: DraftContent, { at = new Date().toISOString(), typed = false } = {}) {
    waiting.set(key, { content, at });
    sealIn(PAUSE, key, typed);
    changed();
}

export function dropDraft(key: string) {
    if (!isForeign(key)) remove(key);
    letGo(key);
}

/** Also one that this tab did not open. */
export function discardStored(key: string) {
    remove(key);
    letGo(key);
}

function letGo(key: string) {
    clearTimeout(timers.get(key));
    timers.delete(key);
    waiting.delete(key);
    mine.delete(key);
    troubles.delete(key);
    changed();
}

function isForeign(key: string) {
    const stored = read(key);

    return stored !== null && stored.sealed !== mine.get(key)?.sealed;
}

function sealIn(delay: number, key: string, typed = false) {
    clearTimeout(timers.get(key));
    timers.set(
        key,
        setTimeout(() => void seal(key, typed), delay),
    );
}

async function seal(key: string, typed: boolean) {
    const draft = waiting.get(key);
    if (!draft) return;
    const again = (trouble: Trouble) => {
        if (waiting.get(key) !== draft) return;
        troubles.set(key, trouble);
        sealIn(AGAIN, key);
        changed();
    };
    if (!typed && isForeign(key)) return again('elsewhere');
    try {
        const { content, at } = draft;
        // Somebody who types is using the hub; asking again by itself is not.
        const headers = typed ? {} : UNATTENDED;
        const { sealed } = await postJson<{ sealed: string }>(pathOf(content.service), { content }, headers);
        // Typed into, saved or discarded meanwhile.
        if (waiting.get(key) !== draft) return;
        if (isForeign(key)) return again('elsewhere');
        window.localStorage.setItem(key, JSON.stringify({ sealed, at } satisfies Sealed));
        letGo(key);
        mine.set(key, { sealed, draft, typed: true });
    } catch {
        again('unanswered');
    }
}

/** What another tab did to the drafts of this browser. */
function heard({ key }: StorageEvent) {
    if (key?.startsWith(FORGOTTEN)) return forgetHere(Number(key.slice(FORGOTTEN.length)));
    if (!key || !shown.has(key)) return;
    const own = mine.get(key);
    const replaced = own?.typed && !waiting.has(key) && read(key)?.sealed !== own.sealed;
    if (replaced) {
        waiting.set(key, own.draft);
        changed();
    }
    // One that is only just being typed is sealed in its own time.
    if (replaced || troubles.has(key)) sealIn(0, key);
}

if (typeof window !== 'undefined') window.addEventListener('storage', heard);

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
    if (content) {
        const draft = { content, at: stored.at };
        const own = mine.get(key);
        mine.set(key, { sealed: stored.sealed, draft, typed: own?.sealed === stored.sealed && own.typed });

        return draft;
    }
    remove(key);

    return 'lost';
}

/** The newest Compose draft of a service that belongs to another file than `source`. */
export function otherDraft(account: number, service: string, source: string): { source: string; at: string } | null {
    const all = composeKey(account, service, '');
    const others = keysOf(all)
        .filter((key) => key !== all + source)
        .map((key) => ({ source: key.slice(all.length), at: waiting.get(key)?.at ?? read(key)?.at ?? '' }));

    return others.sort((a, b) => b.at.localeCompare(a.at))[0] ?? null;
}

/** Whether this browser holds an unsaved text of a service. */
export const hasDraft = (account: number, service: string) => keysOf(ofService(account, service)).length > 0;

/** At logout. */
export function forgetDrafts(account: number) {
    try {
        window.localStorage.setItem(FORGOTTEN + account, new Date().toISOString());
    } catch {
        // Nothing was stored either.
    }
    keysOf(`${PREFIX}${account}:`).forEach(discardStored);
}

function forgetHere(account: number) {
    const own = `${PREFIX}${account}:`;
    [...waiting.keys(), ...mine.keys()].filter((key) => key.startsWith(own)).forEach(letGo);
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
