import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';

import { hasUnsaved } from '@/lib/unsavedText';

import { isUnderWay, showUpload, startUpload, stopUpload, uploadNow } from './backupUpload';

type Reply = [status: number, body?: object];

/** What was asked, and the answers the hub gives in order. */
let asked: { method: string; url: string; polled: boolean; bytes: number }[];
let replies: Reply[];

beforeEach(() => {
    asked = [];
    replies = [[201, { upload: 'u1', part: 4 }]];
    vi.stubGlobal('document', { cookie: '' });
    vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
        const headers = init.headers as Record<string, string>;
        const bytes = init.body instanceof Blob ? init.body.size : 0;
        asked.push({ method: init.method!, url, polled: 'X-Hub-Poll' in headers, bytes });
        if (init.method === 'DELETE') return new Response(null, { status: 204 });
        const [status, body] = replies.shift() ?? [500];
        if (status === 0) throw new TypeError('Failed to fetch');
        return new Response(JSON.stringify(body ?? {}), { status });
    });
});
afterEach(() => {
    stopUpload();
    vi.unstubAllGlobals();
});

const file = () => new File(['0123456789'], 'wiki.tar');
const parts = () => asked.filter(({ method }) => method === 'PUT').map(({ url }) => url.split('offset=')[1]);

test('a file goes to the hub in parts and is stored', async () => {
    const comparison = { level: 'slight', differences: [] };
    replies.push(
        [200, { state: 'receiving', received: 4, comparison }],
        [200, { state: 'receiving', received: 8 }],
        [200, { state: 'receiving', received: 10 }],
        [202],
        [200, { state: 'checking', received: 10 }],
        [200, { state: 'stored', received: 10 }],
    );
    await startUpload('s1', file(), 0);

    expect(asked.map(({ method, bytes }) => `${method} ${bytes}`)).toEqual([
        'POST 0',
        'PUT 4',
        'PUT 4',
        'PUT 2',
        'POST 0',
        'GET 0',
        'GET 0',
        'DELETE 0',
    ]);
    expect(uploadNow()).toMatchObject({ phase: 'stored', received: 10, comparison });
    // Only the first request is the reader's own.
    expect(asked.map(({ polled }) => polled)).toEqual([false, true, true, true, true, true, true, true]);
    expect(hasUnsaved()).toBe(false);
});

test('it goes on from what the hub has after a lock, a lost answer and a restart', async () => {
    replies.push(
        [200, { state: 'receiving', received: 4 }],
        [403],
        [403],
        [200, { state: 'receiving', received: 4 }],
        [0],
        // The part had arrived, only its answer was lost.
        [200, { state: 'receiving', received: 8 }],
        [409, { received: 8 }],
        [200, { state: 'receiving', received: 10 }],
        [202],
        // It was reading the file when it restarted.
        [502],
        [200, { state: 'receiving', received: 10 }],
        [202],
        [200, { state: 'stored', received: 10 }],
    );
    await startUpload('s1', file(), 0);

    expect(parts()).toEqual(['0', '4', '4', '8', '8']);
    expect(asked.filter(({ url }) => url.endsWith('/completions'))).toHaveLength(2);
    expect(uploadNow()?.phase).toBe('stored');
});

test('what the hub refuses ends it, with the reason', async () => {
    replies.push([422, { error: 'This file is not a backup.' }]);
    await startUpload('s1', file(), 0);
    expect(uploadNow()).toMatchObject({ phase: 'failed', error: 'This file is not a backup.' });
    expect(isUnderWay(uploadNow())).toBe(false);
    expect(asked.at(-1)).toMatchObject({ method: 'DELETE', url: '/backup-uploads/u1' });

    replies = [[422, { error: 'Add an S3 destination first.' }]];
    await startUpload('s1', file(), 0);
    expect(uploadNow()?.error).toBe('Add an S3 destination first.');

    showUpload(null);
    expect(uploadNow()).toBeNull();
});

test('a stopped upload is forgotten by the hub, and holds the page no longer', async () => {
    replies.push(...Array.from({ length: 500 }, (): Reply => [403]));
    const running = startUpload('s1', file(), 5);
    await vi.waitFor(() => expect(uploadNow()?.phase).toBe('locked'));
    expect(hasUnsaved()).toBe(true);

    stopUpload();
    await running;
    expect(uploadNow()).toBeNull();
    expect(asked.at(-1)).toMatchObject({ method: 'DELETE', url: '/backup-uploads/u1' });
    expect(hasUnsaved()).toBe(false);
});
