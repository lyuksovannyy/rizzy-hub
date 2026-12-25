import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';
import type { ReactNode } from 'react';

/**
 * A prop that follows once the page is there. An action answers with a page that is still waiting
 * for it; the last value does meanwhile. `error` is set once the hub didn't answer, for a list to
 * show: without it the page would wait for ever.
 */
export function useDeferred<T extends object>(prop: string, value: T | undefined, what: string) {
    const [known, setKnown] = useState(value);
    if (value && value !== known) setKnown(value);
    const [failed, setFailed] = useState(false);
    const [asking, setAsking] = useState(false);

    useEffect(() => {
        let answered = false;
        const stop = [
            router.on('start', ({ detail: { visit } }) => {
                if (!visit.only.includes(prop)) return;
                answered = false;
                setAsking(true);
            }),
            router.on('success', ({ detail: { page } }) => {
                if (page.props[prop] !== undefined) answered = true;
            }),
            // Inertia calls a visit that got no answer completed too.
            router.on('finish', ({ detail: { visit } }) => {
                if (!visit.only.includes(prop)) return;
                setAsking(false);
                if (visit.completed) setFailed(!answered);
            }),
        ];
        return () => {
            for (const off of stop) off();
        };
    }, [prop]);

    const error: ReactNode = failed && (
        <span className="flex flex-wrap items-center gap-x-3 gap-y-2">
            <span className="min-w-0 flex-1 basis-60">Could not read {what}: the hub did not answer.</span>
            <button
                type="button"
                className="btn-ghost"
                aria-disabled={asking}
                onClick={({ currentTarget }) => {
                    if (asking) return;
                    // This button goes once there is an answer; the list around it stays.
                    currentTarget.closest<HTMLElement>('[tabindex="-1"]')?.focus();
                    router.reload({ only: [prop] });
                }}
            >
                {asking ? 'Reading…' : 'Try again'}
            </button>
        </span>
    );

    return { known, error };
}
