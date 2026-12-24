import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { RefObject } from 'react';

interface Fit {
    key: string;
    /** How many columns have made room. One more than there are to give up means no table fits at all. */
    given: number;
    /** What the table needed each time it gave one up, so the column returns only when there is room. */
    needs: number[];
}

/**
 * How many columns a table must give up to fit its list. It measures the real table before the browser
 * paints, so nothing flickers. Rows that come and go only ever take columns away: a table must not
 * rearrange itself while it is read. Give `key` a new value to start over.
 */
export function useColumnFit(root: RefObject<HTMLElement | null>, key: string, most: number): number {
    const [kept, setFit] = useState<Fit>({ key, given: 0, needs: [] });
    const fit = kept.key === key ? kept : { key, given: 0, needs: [] };

    const measure = () => {
        const { given, needs } = fit;
        const room = root.current?.clientWidth ?? 0;
        if (room === 0) return;
        const box = root.current?.querySelector<HTMLElement>('[data-list-table]');
        if (box && box.scrollWidth > box.clientWidth + 1) {
            if (given <= most) setFit({ key, given: given + 1, needs: [...needs.slice(0, given), box.scrollWidth] });
        } else if (given > 0 && (box?.clientWidth ?? room - 2) >= needs[given - 1]) {
            setFit({ ...fit, given: given - 1 });
        }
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
        return () => observer.disconnect();
    }, [root]);

    return fit.given;
}
