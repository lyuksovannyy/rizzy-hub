import { useEffect } from 'react';
import type { RefObject } from 'react';

/**
 * Keeps an element where it is in the window while somebody types in it, whatever grows or shrinks above
 * it: the page scrolls by as much, before it is painted. The browser does this by itself only once what
 * grows is out of view, and not every browser does; where this one acts, `app.css` keeps it from doing so.
 */
export function useSteadyPlace(ref: RefObject<HTMLElement | null>) {
    useEffect(() => {
        const element = ref.current;
        if (!element) return;
        const place = () => element.getBoundingClientRect().top + window.scrollY;
        let before = place();
        const observer = new ResizeObserver(() => {
            const now = place();
            const moved = now - before;
            before = now;
            if (moved && element.contains(document.activeElement)) {
                window.scrollBy({ top: moved, behavior: 'instant' });
            }
        });
        // All of them: a move that nobody watched would count at the next change, wherever that is.
        for (let around = element.parentElement; around; around = around.parentElement) observer.observe(around);
        return () => observer.disconnect();
    }, [ref]);
}
