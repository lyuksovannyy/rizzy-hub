import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';

import { followLog } from '@/lib/followLog';

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

/** Follows a log whose requests end like `answers`: a status, or null for one that fails. */
async function follow(status: string, answers: (string | null)[], unattended = false) {
    const asked: boolean[] = [];
    const seen: string[] = [];
    const stop = followLog({
        status,
        unattended,
        ask: async (unattended) => {
            const answer = answers[asked.length];
            asked.push(unattended);
            if (!answer) throw new Error('502');
            return { status: answer };
        },
        onAnswer: (answer) => seen.push(answer.status),
        onFailure: () => seen.push('failure'),
    });
    await vi.advanceTimersByTimeAsync(10_000);
    stop();

    return { asked, seen };
}

test('stops once the operation has ended', async () => {
    expect((await follow('running', ['running', 'running', 'succeeded'])).seen).toEqual([
        'running',
        'running',
        'succeeded',
    ]);
    expect((await follow('failed', ['failed'])).asked).toHaveLength(1);
});

test('a failed request does not end what still runs as far as anyone knows', async () => {
    expect((await follow('running', ['running', null, null, 'failed'])).seen).toEqual([
        'running',
        'failure',
        'failure',
        'failed',
    ]);
});

test('a finished log that will not load waits for the reader', async () => {
    expect((await follow('failed', [null, 'failed'])).seen).toEqual(['failure']);
});

test('only the first request can count as someone using the hub', async () => {
    expect((await follow('running', ['running', 'running', 'succeeded'])).asked).toEqual([false, true, true]);
    expect((await follow('running', ['running', 'succeeded'], true)).asked).toEqual([true, true]);
});
