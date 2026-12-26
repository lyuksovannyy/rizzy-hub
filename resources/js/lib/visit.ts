import type { ActiveVisit, PendingVisit } from '@inertiajs/core';

/** The path of a page's address, without its query and its `#main` from the skip link. */
export const pathOf = (url: string) => url.split(/[?#]/)[0];

/** Whether a visit opens a page, instead of refreshing a part of the one that is open or sending a form. */
export function opensPage({
    method,
    async,
    only,
    except,
}: Pick<PendingVisit | ActiveVisit, 'method' | 'async' | 'only' | 'except'>): boolean {
    return method === 'get' && !async && only.length === 0 && except.length === 0;
}
