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
        const around = element?.parentElement;
        if (!element || !around) return;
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
        observer.observe(around);
        return () => observer.disconnect();
    }, [ref]);
}
