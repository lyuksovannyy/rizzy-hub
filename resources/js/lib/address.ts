import { router } from '@inertiajs/react';

/**
 * Coming back from another site loads the page again, and Inertia then puts the address it once stored
 * with the page in the address bar. Lists and tabs have changed theirs since, so the one the browser
 * came back to returns. Call it before the app starts.
 */
export function keepAddress() {
    const { href, pathname } = window.location;
    const stop = router.on('navigate', () => {
        stop();
        if (window.location.pathname === pathname && window.location.href !== href) {
            window.history.replaceState(window.history.state, '', href);
        }
    });
}
