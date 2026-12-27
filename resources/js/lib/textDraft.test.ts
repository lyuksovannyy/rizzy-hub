import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';

import {
    composeKey,
    dropDraft,
    dropOldDrafts,
    envKey,
    forgetDrafts,
    hasDraft,
    keepDraft,
    openDraft,
    otherDraft,
} from './textDraft';

const service = 'a0b1';
const byHand = composeKey(1, service, '');
const inRepository = composeKey(1, service, 'deploy/compose.yaml');
const env = envKey(1, service);

/** The hub: it seals by turning the text around. */
let away = false;
const turned = (text: string) => text.split('').reverse().join('');
const hub = vi.fn(async (_url: string, { body }: { body: string }) => {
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
    vi.stubGlobal('window', {
        localStorage: {
            getItem: (key: string) => stored.get(key) ?? null,
            setItem: (key: string, value: string) => stored.set(key, value),
            removeItem: (key: string) => stored.delete(key),
            key: (i: number) => [...stored.keys()][i] ?? null,
            get length() {
                return stored.size;
            },
        },
    });
    vi.stubGlobal('document', { cookie: '' });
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
    expect(otherDraft(1, service, 'deploy/compose.yaml')).toEqual({ path: '', at: '2026-12-28T10:00:00.000Z' });

    keepDraft(inRepository, { ...typed('git'), path: 'deploy/compose.yaml' });
    expect(otherDraft(1, service, '')?.path).toBe('deploy/compose.yaml');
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
