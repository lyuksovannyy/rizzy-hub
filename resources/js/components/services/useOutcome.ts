import { router } from '@inertiajs/react';
import { useEffect, useRef } from 'react';

/** How the last operation or backup of a service ended, in the hub's words. */
export interface Outcome {
    uuid: string;
    ok: boolean;
    text: string;
}

const beginnings: Record<string, string> = {
    deploy: 'Deploying…',
    stop: 'Stopping…',
    restore: 'Restoring…',
    remove: 'Removing…',
};

/**
 * Keeps the message on top true: it says what began, and how that ended once it has. `action` is what
 * is being done to the service now, `outcome` is null meanwhile.
 */
export function useOutcome(action: string | null, outcome: Outcome | null) {
    const known = useRef({ action, uuid: outcome?.uuid });

    useEffect(() => {
        const before = known.current;
        if (action !== null) {
            known.current = { ...before, action };
            if (action !== before.action && beginnings[action]) say(true, beginnings[action]);
            return;
        }
        known.current = { action, uuid: outcome?.uuid };
        if (outcome && outcome.uuid !== before.uuid) say(outcome.ok, outcome.text);
    }, [action, outcome]);
}

const say = (ok: boolean, text: string) => router.flash({ toast: ok ? text : null, error: ok ? null : text });
