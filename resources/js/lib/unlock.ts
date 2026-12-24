import { router, usePage } from '@inertiajs/react';
import { useEffect, useReducer, useSyncExternalStore } from 'react';
import type { MouseEvent } from 'react';

import type { SharedProps } from '@/types';

/** An unlock asked for in place: the page it was asked on, where to go afterwards, and what to focus again if it is closed. */
export interface UnlockRequest {
    from: string;
    to: string;
    trigger: HTMLElement | null;
    /** Runs once unlocked, to carry on with what asked for it. */
    afterwards: (() => void) | null;
}

/**
 * Tells the server which requests a page sends by itself, so a polling tab left open still
 * locks after the idle hour. `usePoll` and `router.poll` are marked here for every page, and
 * so are deferred props: the visit they follow already counted, if someone made it. A reload
 * nobody asked for goes through `reloadUnattended`, and a hand-written `fetch` on a timer must
 * send the header itself.
 */
export const POLL_HEADER = 'X-Hub-Poll';

router.on('before', ({ detail: { visit } }) => {
    if (('poll' in visit && visit.poll) || ('deferredProps' in visit && visit.deferredProps)) {
        visit.headers[POLL_HEADER] = '1';
    }
});

/** Reloads the page's props without counting as someone using the hub, such as when a deploy ends. */
export function reloadUnattended() {
    router.reload({ headers: { [POLL_HEADER]: '1' } });
}

let current: UnlockRequest | null = null;
const listeners = new Set<() => void>();

function emit() {
    listeners.forEach((listener) => listener());
}

/** Opens the unlock dialog over the current page. `to` defaults to the page itself. */
export function requestUnlock(to?: string, trigger?: HTMLElement | null, afterwards?: () => void) {
    current = {
        from: localPath(window.location.pathname + window.location.search),
        to: localPath(to ?? window.location.href),
        trigger: trigger ?? null,
        afterwards: afterwards ?? null,
    };
    emit();
}

export function clearUnlockRequest() {
    current = null;
    emit();
}

/** Closes the dialog after a successful unlock and carries on with what asked for it. */
export function finishUnlockRequest() {
    const afterwards = current?.afterwards;
    clearUnlockRequest();
    afterwards?.();
}

/**
 * How far the server's clock runs ahead of this browser's, in milliseconds. A page restored
 * from history carries an old `now`, which only ever reads lower, so the highest seen wins.
 */
let skew = -Infinity;

/**
 * When full access locks by this browser's clock, or null when it already is locked. Nothing
 * on a signed-in page pushes the idle deadline, so it turns null by itself once that passes.
 */
export function useUnlockDeadline(): number | null {
    const { unlockedUntil, now } = usePage<SharedProps>().props;
    skew = Math.max(skew, now * 1000 - Date.now());
    const deadline = unlockedUntil === null ? null : unlockedUntil * 1000 - skew;
    const [, rerender] = useReducer((n: number) => n + 1, 0);

    useEffect(() => {
        if (deadline === null) {
            return;
        }
        const left = deadline - Date.now();
        if (left <= 0) {
            return;
        }
        const timer = window.setTimeout(rerender, Math.min(left + 50, 2 ** 31 - 1));
        return () => window.clearTimeout(timer);
    }, [deadline]);

    return deadline !== null && deadline > Date.now() ? deadline : null;
}

/** Whether full access is unlocked right now. */
export function useUnlocked(): boolean {
    return useUnlockDeadline() !== null;
}

/** Once an unlock runs out, the page asks the server again, at most once per deadline. */
let reloadedFor: number | null = null;

/**
 * Reloads the page's props once its unlock has run out, so data shown only while unlocked
 * goes away and the unlock dialog gets its methods. When another tab kept the unlock going, the
 * answer brings the new deadline instead.
 */
export function useReloadWhenLocked() {
    const { unlockedUntil } = usePage<SharedProps>().props;
    const unlocked = useUnlocked();

    useEffect(() => {
        if (unlocked || unlockedUntil === null || reloadedFor === unlockedUntil) {
            return;
        }
        const timer = window.setTimeout(() => {
            reloadedFor = unlockedUntil;
            reloadUnattended();
        }, 2000);
        return () => window.clearTimeout(timer);
    }, [unlocked, unlockedUntil]);
}

export function useUnlockRequest(): UnlockRequest | null {
    return useSyncExternalStore(
        (listener) => {
            listeners.add(listener);
            return () => listeners.delete(listener);
        },
        () => current,
        () => null,
    );
}

/**
 * For a link to a locked page: a plain click asks to unlock in place, then follows it.
 * Middle, modifier and new-tab clicks still load the link, which shows the locked page.
 */
export function unlockFirst(event: MouseEvent<Element>, locked: boolean) {
    const link = event.currentTarget.closest('a');
    if (!locked || !link || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
        return;
    }
    event.preventDefault();
    requestUnlock(link.href, link);
}

/**
 * A same-origin path, query and hash; anything else becomes Home. The server takes only a
 * path that starts with one `/` and holds no `\` or control characters, so this checks the same.
 */
export function localPath(href: string): string {
    try {
        const url = new URL(href, window.location.origin);
        const path = `${url.pathname}${url.search}${url.hash}`;
        const local = url.origin === window.location.origin && path.startsWith('/') && !path.startsWith('//');

        return local && !path.includes('\\') && !hasControl(path) ? path : '/';
    } catch {
        return '/';
    }
}

function hasControl(text: string): boolean {
    for (let i = 0; i < text.length; i++) {
        const code = text.charCodeAt(i);
        if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) {
            return true;
        }
    }
    return false;
}
