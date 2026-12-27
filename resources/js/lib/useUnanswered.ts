import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

/**
 * Whether the hub did not answer when the page last asked for the deferred prop `name`. Inertia
 * asks once and says nothing when that fails, so the page would wait for ever.
 */
export function useUnanswered(name: string): boolean {
    const [unanswered, setUnanswered] = useState(false);

    useEffect(() => {
        const answered = new Set<string>();
        const note = ({ detail: { visitId } }: { detail: { visitId?: string } }) => {
            if (visitId) answered.add(visitId);
        };
        const stops = [
            // An answer that carries form errors ends as `error`, but the props came with it.
            router.on('success', note),
            router.on('error', note),
            router.on('finish', ({ detail: { visit } }) => {
                const came = answered.delete(visit.id);
                if (visit.cancelled || visit.interrupted || !visit.only.includes(name)) return;
                if (came) setUnanswered(false);
                // A failed poll says nothing: the next one asks again.
                else if (!('poll' in visit && visit.poll)) setUnanswered(true);
            }),
        ];
        return () => stops.forEach((stop) => stop());
    }, [name]);

    return unanswered;
}
