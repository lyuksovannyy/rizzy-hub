import { useEffect, useState } from 'react';

/** Where the sidebar stands beside the page, and where a phone's layout begins. */
export const desktopQuery = '(min-width: 64rem)';
export const phoneQuery = '(max-width: 39.99rem)';
/** A phone too narrow, or with text too large, for all of the top bar. In CSS it is `max-[22rem]:`. */
export const crampedQuery = '(max-width: 21.99rem)';

/** Whether a media query matches, kept up to date. `onServer` is the answer without a window. */
export function useMedia(media: string, onServer = false): boolean {
    const [matches, setMatches] = useState(() =>
        typeof window === 'undefined' ? onServer : matchMedia(media).matches,
    );

    useEffect(() => {
        const query = matchMedia(media);
        const update = () => setMatches(query.matches);
        update();
        query.addEventListener('change', update);

        return () => query.removeEventListener('change', update);
    }, [media]);

    return matches;
}
