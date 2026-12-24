import { router, usePage } from '@inertiajs/react';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import { storageKey } from '@/components/ui/Pagination';
import { isNarrowed, readPrefs, readQuery, writeQuery } from '@/lib/list';
import type { Prefs, Query, Spec } from '@/lib/list';
import type { SharedProps } from '@/types';

type Known = Parameters<typeof readPrefs>[2];

/** The parameters in a fixed order, to tell whether two URLs mean the same. */
const canonical = (params: URLSearchParams) =>
    [...params]
        .map((entry) => entry.join('='))
        .sort()
        .join('&');

function read(key: string): string | null {
    try {
        return window.localStorage.getItem(key);
    } catch {
        return null;
    }
}

/**
 * A list's state. The query lives in the URL (rewritten in place, so Back returns to the list as it
 * was left); columns, page size, view and folded groups live in this browser, per account and list.
 */
export function useListState<T>(
    id: string,
    spec: Spec<T>,
    known: Known,
    server: { only: string[]; onChange?: (query: Query) => void } | null,
) {
    const { auth } = usePage<SharedProps>().props;
    const prefsKey = `rizzy:list:v1:${auth?.id ?? 'guest'}:${id}`;

    const [prefs, setPrefsState] = useState<Prefs>(() => readPrefs(read(prefsKey), read(storageKey(id)), known));
    const [query, setQueryState] = useState<Query>(() =>
        readQuery(new URLSearchParams(window.location.search), id, spec, prefs.size),
    );
    /** Groups folded while searching. Every group with a hit starts open then, and none of it is remembered. */
    const [searchFolds, setSearchFolds] = useState<Record<string, boolean>>({});
    const [busy, setBusy] = useState(false);

    const latest = useRef({ query, spec, server });
    latest.current = { query, spec, server };
    const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
    const cancel = useRef<(() => void) | null>(null);

    /** Makes the address bar match the list. */
    const syncUrl = useCallback(() => {
        const url = new URL(window.location.href);
        const before = canonical(url.searchParams);
        writeQuery(url.searchParams, id, latest.current.spec, latest.current.query);
        if (canonical(url.searchParams) !== before) window.history.replaceState(window.history.state, '', url);
    }, [id]);

    const commit = useCallback(() => {
        timer.current = undefined;
        syncUrl();
        const { server: remote, query: wanted } = latest.current;
        if (!remote) return;
        if (remote.onChange) {
            remote.onChange(wanted);
            return;
        }
        cancel.current?.();
        let mine: (() => void) | null = null;
        router.reload({
            only: remote.only,
            replace: true,
            onCancelToken: (token) => {
                mine = () => token.cancel();
                cancel.current = mine;
            },
            onStart: () => setBusy(true),
            onFinish: () => {
                if (cancel.current !== mine) return;
                cancel.current = null;
                setBusy(false);
            },
        });
    }, [syncUrl]);

    const setQuery = useCallback(
        (change: Partial<Query>) => {
            const next = { ...latest.current.query, page: 1, ...change };
            if (isNarrowed(next) !== isNarrowed(latest.current.query)) setSearchFolds({});
            latest.current.query = next;
            setQueryState(next);
            clearTimeout(timer.current);
            // Typing settles first: browsers limit how often the address may change, and a server list asks each time.
            if ('q' in change) timer.current = setTimeout(commit, 250);
            else commit();
        },
        [commit],
    );

    const setPrefs = useCallback(
        (change: (prefs: Prefs) => Prefs) => {
            setPrefsState((current) => {
                const next = change(current);
                try {
                    window.localStorage.setItem(prefsKey, JSON.stringify(next));
                } catch {
                    // Private windows and full storage: the choice lasts for this visit.
                }
                return next;
            });
        },
        [prefsKey],
    );

    // A stored page size the server hasn't heard of yet.
    useEffect(() => {
        const { server: remote, spec: allowed, query: wanted } = latest.current;
        if (!remote) return;
        const sent = readQuery(new URLSearchParams(window.location.search), id, allowed);
        if (sent.size !== wanted.size) commit();
    }, [id, commit]);

    /*
     * Inertia puts each answer's URL in the address bar, and an answer to a poll that left before the
     * last change carries the old one: it would undo the change and add a history entry. Answers to
     * this page get this list's current state written into their URL first. A plain link to the same
     * page is left alone, so it opens the list fresh.
     */
    useEffect(() => {
        const path = window.location.pathname;
        const fresh = new Set<string>();
        const stop = [
            router.on('before', () => {
                if (timer.current === undefined || latest.current.server) return;
                clearTimeout(timer.current);
                timer.current = undefined;
                syncUrl();
            }),
            router.on('start', ({ detail: { visit } }) => {
                const partial = visit.only.length > 0 || visit.except.length > 0;
                if (visit.method === 'get' && !visit.async && !partial) fresh.add(visit.id);
            }),
            router.on('finish', ({ detail: { visit } }) => {
                fresh.delete(visit.id);
            }),
            router.on('beforeUpdate', ({ detail: { page } }) => {
                const url = new URL(page.url, window.location.origin);
                if (fresh.size > 0 || url.pathname !== path || window.location.pathname !== path) return;
                // Typing that hasn't reached the address bar yet goes there now, or the two would differ.
                syncUrl();
                const before = canonical(url.searchParams);
                writeQuery(url.searchParams, id, latest.current.spec, latest.current.query);
                const after = canonical(url.searchParams);
                if (after === before) return;
                const same = after === canonical(new URLSearchParams(window.location.search));
                page.url = path + (same ? window.location.search : url.search) + url.hash;
            }),
            router.on('success', () => {
                if (fresh.size === 0 && timer.current === undefined && window.location.pathname === path) syncUrl();
            }),
        ];

        return () => {
            clearTimeout(timer.current);
            for (const off of stop) off();
        };
    }, [id, syncUrl]);

    const narrowed = isNarrowed(query);
    const grouping = spec.groupings?.find((candidate) => candidate.id === query.group);
    const stored = prefs.collapsed[query.group ?? ''];
    const folded = useMemo(() => {
        if (!narrowed) return stored ?? {};
        const open = Object.fromEntries((grouping?.groups ?? []).map((group) => [group.key, false]));
        return { ...open, ...searchFolds };
    }, [narrowed, stored, grouping, searchFolds]);

    const fold = (key: string, value: boolean) => {
        if (narrowed) {
            setSearchFolds((current) => ({ ...current, [key]: value }));
            return;
        }
        const group = query.group;
        if (group === null) return;
        setPrefs((current) => ({
            ...current,
            collapsed: { ...current.collapsed, [group]: { ...current.collapsed[group], [key]: value } },
        }));
    };

    return { query, setQuery, prefs, setPrefs, folded, fold, narrowed, busy };
}
