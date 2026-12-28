import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';

import { hasUnsaved } from '@/lib/unsavedText';

import {
    goOn,
    isUnderWay,
    nextUpload,
    percentOf,
    showUpload,
    startUpload,
    stopUpload,
    uploadNow,
} from './backupUpload';

type Reply = [status: number, body?: object];

/** What was asked, and the answers the hub gives in order. */
let asked: { method: string; url: string; polled: boolean; bytes: number; body: unknown }[];
let replies: Reply[];

beforeEach(() => {
    asked = [];
    replies = [[201, { upload: 'u1', part: 4 }]];
    vi.stubGlobal('document', { cookie: '' });
    vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
        const headers = init.headers as Record<string, string>;
        const bytes = init.body instanceof Blob ? init.body.size : 0;
        asked.push({ method: init.method!, url, polled: 'X-Hub-Poll' in headers, bytes, body: init.body });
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

test('how far an upload is, also of an empty file', () => {
    expect(percentOf({ received: 2, size: 3 })).toBe(66);
    expect(percentOf({ received: 0, size: 0 })).toBe(0);
});

test('a file goes to the hub in parts and is stored', async () => {
    const comparison = { level: 'none', differences: [] };
    replies.push(
        [200, { state: 'receiving', received: 4, comparison }],
        [200, { state: 'receiving', received: 8 }],
        [200, { state: 'receiving', received: 10 }],
        [202],
        [200, { state: 'checking', received: 10 }],
        [200, { state: 'storing', received: 10 }],
        // The hub needs nobody for the rest, so a lock is no trouble.
        [403],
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
        'GET 0',
        'GET 0',
        'DELETE 0',
    ]);
    expect(uploadNow()).toMatchObject({ phase: 'stored', received: 10, comparison });
    // Only the first request is the reader's own.
    expect(asked.map(({ polled }) => polled)).toEqual([false, ...Array(9).fill(true)]);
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

test('what differs from the service waits for its reader, and again when it gets worse', async () => {
    const slight = { level: 'slight', differences: [] };
    const major = { level: 'major', differences: [] };
    replies.push(
        [200, { state: 'receiving', received: 4, comparison: slight }],
        [200, { state: 'receiving', received: 8, comparison: slight }],
        [200, { state: 'receiving', received: 10, comparison: slight }],
        // Somebody saved the service meanwhile.
        [409, { comparison: major }],
        [202],
        [200, { state: 'stored', received: 10 }],
    );
    const running = startUpload('s1', file(), 0);
    await vi.waitFor(() => expect(uploadNow()).toMatchObject({ phase: 'asking', comparison: slight }));
    expect(parts()).toEqual(['0']);

    goOn();
    await vi.waitFor(() => expect(uploadNow()).toMatchObject({ phase: 'asking', comparison: major }));
    expect(parts()).toEqual(['0', '4', '8']);
    expect(isUnderWay(uploadNow())).toBe(true);

    goOn();
    await running;
    const agreed = asked.filter(({ url }) => url.endsWith('/completions')).map(({ body }) => body);
    expect(agreed).toEqual(['{"accepts":"slight"}', '{"accepts":"major"}']);
    expect(uploadNow()?.phase).toBe('stored');
});

test('an upload that is not wanted after all ends while it waits', async () => {
    replies.push([200, { state: 'receiving', received: 4, comparison: { level: 'major', differences: [] } }]);
    const running = startUpload('s1', file(), 0);
    await vi.waitFor(() => expect(uploadNow()?.phase).toBe('asking'));

    stopUpload();
    await running;
    expect(parts()).toEqual(['0']);
    expect(asked.at(-1)).toMatchObject({ method: 'DELETE', url: '/backup-uploads/u1' });
});

test('what no storage took says so, and one that is being stored makes place for the next', async () => {
    const error = 'No destination accepted the backup. The hub keeps the file for a day: try again.';
    replies.push([200, { state: 'receiving', received: 10 }], [202], [200, { state: 'unstored', received: 10, error }]);
    await startUpload('s1', file(), 0);
    expect(uploadNow()).toMatchObject({ phase: 'unstored', error });

    replies = [
        [201, { upload: 'u2', part: 10 }],
        [200, { state: 'receiving', received: 10 }],
        [202],
        ...Array.from({ length: 500 }, (): Reply => [200, { state: 'storing', received: 10 }]),
    ];
    const running = startUpload('s1', file(), 5);
    await vi.waitFor(() => expect(uploadNow()?.phase).toBe('storing'));
    expect(hasUnsaved()).toBe(false);
    showUpload('s1');
    expect(uploadNow()?.phase).toBe('storing');
    nextUpload();
    await running;
    expect(uploadNow()).toBeNull();
    expect(asked.at(-1)?.method).not.toBe('DELETE');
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
