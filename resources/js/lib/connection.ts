import { router } from '@inertiajs/react';
import { useSyncExternalStore } from 'react';

import { POLL_HEADER } from '@/lib/unlock';
import { opensPage } from '@/lib/visit';

/** What the hub did not answer: a message to show, or null while it does. */
let lost: string | null = null;
const listeners = new Set<() => void>();
/** Visits someone made that have not ended. A poll that fails says nothing: the next one asks again. */
const asked = new Map<string, 'page' | 'action'>();

function say(message: string | null) {
    if (message === lost) return;
    lost = message;
    listeners.forEach((listener) => listener());
}

router.on('start', ({ detail: { visit } }) => {
    if (visit.headers[POLL_HEADER]) return;
    asked.set(visit.id, opensPage(visit) ? 'page' : 'action');
    say(null);
});
router.on('finish', ({ detail: { visit } }) => void asked.delete(visit.id));

router.on('networkError', (event) => {
    event.preventDefault();
    const kinds = [...asked.values()];
    if (kinds.includes('action')) {
        say('The hub did not answer. Nothing may have changed: check, then try again.');
    } else if (kinds.length > 0) {
        say('The hub did not answer, so the page did not open. Check that the hub is on, then try again.');
    }
});

export const forgetLost = () => say(null);

/** Why the last thing the reader did had no effect, when that is because the hub could not be reached. */
export function useLost(): string | null {
    return useSyncExternalStore(
        (listener) => {
            listeners.add(listener);
            return () => listeners.delete(listener);
        },
        () => lost,
        () => null,
    );
}
