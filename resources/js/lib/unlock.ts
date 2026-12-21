import { useSyncExternalStore } from 'react';
import type { MouseEvent } from 'react';

/** An unlock asked for in place: the page it was asked on, where to go afterwards, and what to focus again if it is closed. */
export interface UnlockRequest {
    from: string;
    to: string;
    trigger: HTMLElement | null;
}

let current: UnlockRequest | null = null;
const listeners = new Set<() => void>();

function emit() {
    listeners.forEach((listener) => listener());
}

/** Opens the unlock dialog over the current page. `to` defaults to the page itself. */
export function requestUnlock(to?: string, trigger?: HTMLElement | null) {
    current = {
        from: localPath(window.location.pathname + window.location.search),
        to: localPath(to ?? window.location.href),
        trigger: trigger ?? null,
    };
    emit();
}

export function clearUnlockRequest() {
    current = null;
    emit();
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

/** A same-origin path, query and hash; anything that points elsewhere becomes Home. */
export function localPath(href: string): string {
    try {
        const url = new URL(href, window.location.origin);
        return url.origin === window.location.origin ? `${url.pathname}${url.search}${url.hash}` : '/';
    } catch {
        return '/';
    }
}
