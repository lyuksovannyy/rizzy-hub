import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';

import {
    composeKey,
    discardStored,
    dropDraft,
    dropOldDrafts,
    envKey,
    forgetDrafts,
    hasDraft,
    hasUnsealed,
    keepDraft,
    namesOf,
    openDraft,
    otherDraft,
    sourceOf,
    troubleOf,
} from './textDraft';

const service = 'a0b1';
const byHand = composeKey(1, service, '');
const git = {
    provider: { uuid: 'p1', name: 'Forgejo', kind: 'forgejo' as const, base_url: '' },
    repository: 'me/wiki',
    url: null,
    branch: 'main',
    compose_path: 'deploy/compose.yaml',
};
const inRepository = composeKey(1, service, sourceOf(git));
const env = envKey(1, service);

/** The hub: it seals by turning the text around. */
let away = false;
let storageListeners: ((event: Partial<StorageEvent>) => void)[] = [];
const beforeUnload = new Set<unknown>();
const turned = (text: string) => text.split('').reverse().join('');
const hub = vi.fn(async (_url: string, { body }: { body: string; headers: Record<string, string> }) => {
    if (away) throw new TypeError('Failed to fetch');
    const { content, sealed } = JSON.parse(body) as { content?: object; sealed?: string };
    const answer = content
        ? { sealed: turned(JSON.stringify(content)) }
        : sealed === 'broken'
          ? { error: "This draft can't be opened any more." }
          : { content: JSON.parse(turned(sealed!)) as object };

    return { ok: true, json: async () => answer };
});

beforeEach(() => {
    vi.useFakeTimers({ now: Date.parse('2026-12-28T10:00:00Z') });
    const stored = new Map<string, string>();
    storageListeners = [];
    beforeUnload.clear();
    const told = (key: string) => {
        const writer = storageListeners;
        // A browser tells the other tabs, and does so later.
        setTimeout(() => writer.forEach((listener) => listener({ key })));
    };
    vi.stubGlobal('window', {
        addEventListener: (name: string, listener: never) => {
            if (name === 'storage') storageListeners.push(listener);
            else beforeUnload.add(listener);
        },
        removeEventListener: (_name: string, listener: never) => beforeUnload.delete(listener),
        localStorage: {
            getItem: (key: string) => stored.get(key) ?? null,
            setItem: (key: string, value: string) => {
                stored.set(key, value);
                told(key);
            },
            removeItem: (key: string) => {
                if (stored.delete(key)) told(key);
            },
            key: (i: number) => [...stored.keys()][i] ?? null,
            get length() {
                return stored.size;
            },
        },
    });
    vi.stubGlobal('document', { cookie: '', addEventListener: () => {} });
    vi.stubGlobal('fetch', hub);
    hub.mockClear();
    away = false;
});

afterEach(() => {
    forgetDrafts(1);
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

const typed = (compose: string) => ({ service, path: '', compose, compose_opened: 'v1' });
const inBrowser = (key: string) => window.localStorage.getItem(key);

test('a text is sealed once typing stops, and the browser never holds it readable', async () => {
    keepDraft(byHand, typed('PASSWORD: a'));
    await vi.advanceTimersByTimeAsync(600);
    keepDraft(byHand, typed('PASSWORD: hunter2'));
    await vi.advanceTimersByTimeAsync(600);
    expect(hub).not.toHaveBeenCalled();
    expect(hasDraft(1, service)).toBe(true);

    await vi.advanceTimersByTimeAsync(400);
    expect(hub).toHaveBeenCalledTimes(1);
    expect(inBrowser(byHand)).not.toContain('hunter2');
    expect(await openDraft(service, byHand)).toEqual({
        content: typed('PASSWORD: hunter2'),
        at: '2026-12-28T10:00:00.600Z',
    });
});

test('while the hub is locked or away the text stays in memory and is tried again', async () => {
    away = true;
    keepDraft(env, { service, env: 'A=1' });
    await vi.advanceTimersByTimeAsync(1000);
    expect(inBrowser(env)).toBeNull();
    expect(await openDraft(service, env)).toMatchObject({ content: { env: 'A=1' } });

    away = false;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(inBrowser(env)).not.toBeNull();
});

test('a draft discarded while it is being sealed does not come back', async () => {
    keepDraft(byHand, typed('a'));
    const sealing = vi.advanceTimersByTimeAsync(1000);
    hub.mockImplementationOnce(async () => {
        dropDraft(byHand);
        return { ok: true, json: async () => ({ sealed: 'x' }) };
    });
    await sealing;

    expect(inBrowser(byHand)).toBeNull();
    expect(hasDraft(1, service)).toBe(false);
});

test('a draft of another file is kept beside the one in use', async () => {
    keepDraft(byHand, typed('by hand'));
    keepDraft(env, { service, env: 'A=1' });
    await vi.advanceTimersByTimeAsync(1000);

    expect(otherDraft(1, service, '')).toBeNull();
    expect(otherDraft(1, service, sourceOf(git))).toEqual({ source: '', at: '2026-12-28T10:00:00.000Z' });

    keepDraft(inRepository, { ...typed('git'), path: 'deploy/compose.yaml' });
    expect(otherDraft(1, service, '')?.source).toBe(sourceOf(git));
    expect(inBrowser(byHand)).not.toBeNull();
});

test('a draft nobody can open is dropped, and one the hub could not look at is not', async () => {
    window.localStorage.setItem(byHand, JSON.stringify({ sealed: 'broken', at: '2026-12-27T10:00:00Z' }));
    away = true;
    await expect(openDraft(service, byHand)).rejects.toThrow();
    expect(inBrowser(byHand)).not.toBeNull();

    away = false;
    expect(await openDraft(service, byHand)).toBe('lost');
    expect(await openDraft(service, byHand)).toBeNull();
});

test('drafts go after two weeks, and at logout those of that account', () => {
    const at = (day: string) => JSON.stringify({ sealed: 'x', at: `2026-12-${day}T10:00:00Z` });
    window.localStorage.setItem(byHand, at('13'));
    window.localStorage.setItem(env, at('15'));
    window.localStorage.setItem(envKey(2, service), at('15'));
    window.localStorage.setItem('rizzy:editor:v1:1:compose', '20');

    dropOldDrafts();
    expect(inBrowser(byHand)).toBeNull();
    expect(inBrowser(env)).not.toBeNull();

    forgetDrafts(1);
    expect(inBrowser(env)).toBeNull();
    expect(inBrowser(envKey(2, service))).not.toBeNull();
    expect(inBrowser('rizzy:editor:v1:1:compose')).toBe('20');
});

test('the same path in another repository or on another branch is another draft', async () => {
    const elsewhere = sourceOf({ ...git, repository: 'me/shop' });
    keepDraft(inRepository, typed('the wiki'));
    await vi.advanceTimersByTimeAsync(1000);

    expect(await openDraft(service, composeKey(1, service, elsewhere))).toBeNull();
    expect(otherDraft(1, service, elsewhere)?.source).toBe(sourceOf(git));
    expect(otherDraft(1, service, sourceOf({ ...git, branch: 'next' }))?.source).toBe(sourceOf(git));
    expect(namesOf(sourceOf(git))).toEqual({ path: 'deploy/compose.yaml', repository: 'me/wiki', branch: 'main' });
    expect(namesOf('compose.yaml').path).toBe('compose.yaml');
    expect(sourceOf(null)).toBe('');
});

test('a text the hub has not sealed holds the page back, and says why it waits', async () => {
    away = true;
    keepDraft(env, { service, env: 'A=1' });
    expect(hasUnsealed()).toBe(true);
    expect(beforeUnload.size).toBe(1);
    expect(troubleOf(env)).toBeNull();

    await vi.advanceTimersByTimeAsync(1000);
    expect(troubleOf(env)).toBe('unanswered');

    away = false;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(hasUnsealed()).toBe(false);
    expect(beforeUnload.size).toBe(0);
    expect(troubleOf(env)).toBeNull();
});

test('typing counts as using the hub, and asking again by itself does not', async () => {
    away = true;
    keepDraft(env, { service, env: 'A=1' }, { typed: true });
    await vi.advanceTimersByTimeAsync(11_000);

    expect(hub.mock.calls.map(([, { headers }]) => 'X-Hub-Poll' in headers)).toEqual([false, true]);
});

/** Another tab: the same storage, a memory of its own. */
async function openTab() {
    vi.resetModules();

    return import('./textDraft');
}

test('a tab neither replaces nor takes away the draft of another one', async () => {
    const a = await openTab();
    const b = await openTab();
    a.showDraft(byHand);
    b.showDraft(byHand);
    a.keepDraft(byHand, typed('from a'), { typed: true });
    await vi.advanceTimersByTimeAsync(1000);
    b.keepDraft(byHand, typed('from b, longer'), { typed: true });
    await vi.advanceTimersByTimeAsync(1000);
    expect(b.troubleOf(byHand)).toBe('elsewhere');
    expect(b.hasUnsealed()).toBe(true);
    expect(await (await openTab()).openDraft(service, byHand)).toMatchObject({ content: { compose: 'from a' } });

    // Saved in a: the place is free for b.
    a.dropDraft(byHand);
    await vi.advanceTimersByTimeAsync(100);
    expect(await (await openTab()).openDraft(service, byHand)).toMatchObject({
        content: { compose: 'from b, longer' },
    });
    expect([b.hasUnsealed(), b.troubleOf(byHand)]).toEqual([false, null]);
    a.dropDraft(byHand);
    expect(inBrowser(byHand)).not.toBeNull();
});

test('a tab that typed on from a draft leaves the one who wrote it its text', async () => {
    const a = await openTab();
    a.showDraft(byHand);
    a.keepDraft(byHand, typed('a'), { typed: true });
    await vi.advanceTimersByTimeAsync(1000);
    const b = await openTab();
    b.showDraft(byHand);
    await b.openDraft(service, byHand);
    b.keepDraft(byHand, typed('a and b'), { typed: true });
    await vi.advanceTimersByTimeAsync(1100);

    expect(b.hasUnsealed()).toBe(false);
    expect(a.troubleOf(byHand)).toBe('elsewhere');
    expect(await a.openDraft(service, byHand)).toMatchObject({ content: { compose: 'a' } });
});

test('a logout in one tab is no reason for another to keep its draft again', async () => {
    const [a, b] = [await openTab(), await openTab()];
    b.showDraft(byHand);
    b.keepDraft(byHand, typed('b'), { typed: true });
    await vi.advanceTimersByTimeAsync(1000);

    a.forgetDrafts(1);
    await vi.advanceTimersByTimeAsync(20_000);
    expect(inBrowser(byHand)).toBeNull();
    expect(b.hasUnsealed()).toBe(false);
});

test('a draft of another file can be discarded without opening it', () => {
    window.localStorage.setItem(byHand, JSON.stringify({ sealed: 'x', at: '2026-12-28T09:00:00Z' }));
    dropDraft(byHand);
    expect(inBrowser(byHand)).not.toBeNull();
    discardStored(byHand);
    expect(inBrowser(byHand)).toBeNull();
});
