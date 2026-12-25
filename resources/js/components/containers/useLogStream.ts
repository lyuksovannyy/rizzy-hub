import { useCallback, useEffect, useState } from 'react';

import { appendLines, takeEvents } from '@/lib/logs';

export type LogState = 'connecting' | 'following' | 'ended' | 'failed' | 'locked' | 'lost';

interface Log {
    lines: string[];
    /** Lines that had to go because the log is longer than the browser should hold. */
    dropped: number;
    state: LogState;
}

const nothing: Log = { lines: [], dropped: 0, state: 'connecting' };

/** New lines are drawn this often, however fast they come. */
const DRAW_EVERY = 200;

/**
 * Follows a log until it ends, the page closes or the hub locks. It never connects again by
 * itself: every request counts as using the hub, and an open log must not keep it unlocked.
 */
export function useLogStream(url: string): Log & { again: () => void } {
    const [log, setLog] = useState(nothing);
    const [attempt, setAttempt] = useState(0);

    useEffect(() => {
        const stop = new AbortController();
        let fresh: string[] = [];
        let state: LogState = 'connecting';
        const draw = () => {
            const more = fresh;
            fresh = [];
            setLog((current) => {
                if (more.length === 0 && current.state === state) return current;
                const [lines, dropped] = appendLines(current.lines, more);
                return { lines, dropped: current.dropped + dropped, state };
            });
        };
        const timer = window.setInterval(draw, DRAW_EVERY);

        const follow = async () => {
            const answer = await fetch(url, {
                credentials: 'same-origin',
                headers: { Accept: 'text/event-stream', 'X-Requested-With': 'XMLHttpRequest' },
                signal: stop.signal,
            });
            if (!answer.ok || !answer.body) {
                state = answer.status === 403 ? 'locked' : 'lost';
                return;
            }
            state = 'following';
            const reader = answer.body.pipeThrough(new TextDecoderStream()).getReader();
            let rest = '';
            for (;;) {
                const { done, value } = await reader.read();
                if (done) break;
                const [events, left] = takeEvents(rest + value);
                rest = left;
                for (const { name, data } of events) {
                    if (name === 'lines') fresh.push(...(data as string[]));
                    if (name === 'closed') state = data as LogState;
                }
            }
            if (state === 'following') state = 'lost';
        };

        setLog(nothing);
        follow()
            .catch(() => {
                state = 'lost';
            })
            .finally(() => {
                window.clearInterval(timer);
                if (!stop.signal.aborted) draw();
            });

        return () => {
            stop.abort();
            window.clearInterval(timer);
        };
    }, [url, attempt]);

    return { ...log, again: useCallback(() => setAttempt((n) => n + 1), []) };
}
