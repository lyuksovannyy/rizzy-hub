import { usePoll } from '@inertiajs/react';
import { useEffect, useRef } from 'react';

import { reloadUnattended } from '@/lib/unlock';

/**
 * Asks for the props in `only` again every 1.5 s while something runs, and for the whole page once
 * it is done. `active` must come from a prop in `only`, not from the rows of a list: the running
 * one may be on another page or filtered out.
 */
export function useFollow(active: boolean, only: string[]) {
    const { start, stop } = usePoll(1500, { only }, { autoStart: false });
    const wasActive = useRef(active);

    useEffect(() => {
        if (active) start();
        else stop();
        if (wasActive.current && !active) reloadUnattended();
        wasActive.current = active;
    }, [active, start, stop]);
}
