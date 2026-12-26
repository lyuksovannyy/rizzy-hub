import { useLayoutEffect, useRef } from 'react';

/**
 * A row of tabs that may be wider than its place. It brings the open tab into view, and marks the
 * edges that still hide something (`data-before`, `data-after`), which is where `.tab-strip` fades.
 */
export function useTabStrip<T extends HTMLElement>(open: string) {
    const row = useRef<T>(null);

    // Not `scrollIntoView`, which would move the page as well.
    useLayoutEffect(() => {
        const strip = row.current;
        const tab = strip?.querySelector('[aria-current="page"], [aria-selected="true"]')?.getBoundingClientRect();
        if (!strip || !tab) return;
        const { left, width } = strip.getBoundingClientRect();
        strip.scrollLeft += tab.left + tab.width / 2 - (left + width / 2);
    }, [open]);

    useLayoutEffect(() => {
        const strip = row.current;
        if (!strip) return;
        const mark = () => {
            // Fractions of a pixel are left over on scaled screens.
            strip.toggleAttribute('data-before', strip.scrollLeft > 1);
            strip.toggleAttribute('data-after', strip.scrollWidth - strip.clientWidth - strip.scrollLeft > 1);
        };
        mark();
        const observer = new ResizeObserver(mark);
        observer.observe(strip);
        // A web font or a count that arrives late changes the tabs, not the row.
        for (const tab of strip.children) observer.observe(tab);
        strip.addEventListener('scroll', mark, { passive: true });
        return () => {
            observer.disconnect();
            strip.removeEventListener('scroll', mark);
        };
    }, []);

    return row;
}
