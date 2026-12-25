import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { RefObject } from 'react';

import { nextFit, roomy } from '@/lib/list';
import type { Fit } from '@/lib/list';

/** The columns of the table that hold the focus or an open popover; '' for any other place in it. */
function columnsInUse(table: HTMLElement): string[] {
    const open = [...table.querySelectorAll('[aria-haspopup][aria-expanded=true]')];
    return [document.activeElement, ...open]
        .filter((element) => element !== null && table.contains(element))
        .map((element) => element!.closest<HTMLElement>('[data-column]')?.dataset.column ?? '');
}

/**
 * Which columns a table must give up to fit its list, out of `spare`. It measures the real table before
 * the browser paints, so nothing flickers. Under one `key` rows that come and go only ever take columns
 * away: a table must not rearrange itself while it is read. A new `key`, for a change the reader made,
 * measures afresh.
 */
export function useColumnFit(root: RefObject<HTMLElement | null>, key: string, spare: string[]): Fit {
    const [kept, setKept] = useState({ key, fit: roomy });
    const fit = kept.key === key ? kept.fit : roomy;
    /** Too wide only because of what is in use. */
    const held = useRef(false);

    const measure = () => {
        const list = root.current;
        if (!list || list.clientWidth === 0) return;
        const table = list.querySelector<HTMLElement>('[data-list-table]');
        // Without a table, the room it would have inside the card's border.
        const room = table?.clientWidth ?? list.clientWidth - 2;
        const needed = table?.scrollWidth ?? null;
        const next = nextFit(fit, { room, needed, spare, inUse: table ? columnsInUse(table) : [] });
        held.current = next === fit && needed !== null && needed > room + 1;
        if (next !== fit || kept.key !== key) setKept({ key, fit: next });
    };
    const latest = useRef(measure);
    latest.current = measure;

    // After every render, because any value may have grown. It settles at once when nothing changed.
    useLayoutEffect(() => latest.current());

    useEffect(() => {
        const element = root.current;
        if (!element) return;
        const again = () => latest.current();
        const observer = new ResizeObserver(again);
        observer.observe(element);
        // Text measures differently once the panel's own font is in.
        void document.fonts?.ready.then(again);
        // The reader may have left what held a column. Not on focusout: a click must land where it was aimed.
        const left = () => held.current && requestAnimationFrame(again);
        document.addEventListener('click', left);
        document.addEventListener('keyup', left);
        return () => {
            observer.disconnect();
            document.removeEventListener('click', left);
            document.removeEventListener('keyup', left);
        };
    }, [root]);

    return fit;
}
