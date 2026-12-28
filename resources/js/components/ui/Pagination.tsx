import { useEffect, useId, useMemo, useState } from 'react';

import Icon from '@/components/ui/Icon';
import { PAGE_SIZES } from '@/lib/list';
import { cn } from '@/lib/utils';

export interface Paged<T> {
    items: T[];
    total: number;
    page: number;
    pages: number;
    size: number;
    setPage: (page: number) => void;
    setSize: (size: number) => void;
}

export const storageKey = (id: string) => `rizzy:page-size:${id}`;

function storedSize(id: string, fallback: number): number {
    if (typeof window === 'undefined') return fallback;
    const saved = Number(window.localStorage.getItem(storageKey(id)));
    return (PAGE_SIZES as readonly number[]).includes(saved) ? saved : fallback;
}

/**
 * One page of `items`. The page size is remembered per list (`id`) in this browser, and the
 * page moves back into range when the list shrinks, after a filter or a delete.
 */
export function usePagination<T>(items: T[], id: string, defaultSize = 25): Paged<T> {
    const [size, setSizeState] = useState(() => storedSize(id, defaultSize));
    const [page, setPageState] = useState(1);
    const pages = Math.max(1, Math.ceil(items.length / size));

    useEffect(() => {
        if (page > pages) setPageState(pages);
    }, [page, pages]);

    const current = Math.min(page, pages);
    const slice = useMemo(() => items.slice((current - 1) * size, current * size), [items, current, size]);

    return {
        items: slice,
        total: items.length,
        page: current,
        pages,
        size,
        setPage: (next) => setPageState(Math.min(Math.max(1, Math.round(next)), pages)),
        setSize: (next) => {
            window.localStorage.setItem(storageKey(id), String(next));
            // Keep the first visible row on screen when the page size changes.
            setPageState(Math.floor(((current - 1) * size) / next) + 1);
            setSizeState(next);
        },
    };
}

/** 1 … 4 5 6 … 12: the first, the last, and the pages around the current one. */
function pageNumbers(page: number, pages: number): (number | 'gap')[] {
    const shown = new Set([1, pages, page - 1, page, page + 1].filter((n) => n >= 1 && n <= pages));
    const sorted = [...shown].sort((a, b) => a - b);
    const out: (number | 'gap')[] = [];
    sorted.forEach((n, i) => {
        if (i > 0 && n - sorted[i - 1] > 1) out.push('gap');
        out.push(n);
    });
    return out;
}

/** A pill with the edge of the buttons around it, like the search field: its word stands beside it. */
const pill = 'input rounded-full py-1 not-focus:ring-line-strong';

/**
 * The controls under a paginated list: where you are, page buttons, rows per page and a
 * page number to jump to. Hidden while everything fits on the smallest page.
 */
export default function Pagination<T>({
    state,
    label,
    place,
}: {
    state: Paged<T>;
    label: string;
    /** Where the reader is, when the list already shows its own total above. */
    place?: string;
}) {
    const [jump, setJump] = useState('');
    const jumpId = useId();

    if (state.total <= PAGE_SIZES[0]) {
        return null;
    }

    const first = (state.page - 1) * state.size + 1;
    const last = Math.min(state.page * state.size, state.total);
    const go = (event: React.FormEvent) => {
        event.preventDefault();
        if (jump.trim() !== '') state.setPage(Number(jump));
        setJump('');
    };
    const button =
        'tap inline-flex min-w-8 items-center justify-center rounded-md px-2 py-1 text-sm tabular-nums off:cursor-default off:opacity-40';

    return (
        <nav
            aria-label={`${label} pages`}
            className="flex flex-wrap items-center gap-x-4 gap-y-2 pt-1 text-sm text-fg-muted"
        >
            <span className="tabular-nums empty:hidden">{place ?? `${first}–${last} of ${state.total}`}</span>

            <div className={cn('flex items-center gap-1', place !== undefined && state.pages === 1 && 'hidden')}>
                <button
                    type="button"
                    className={`${button} not-off:hover:bg-surface-2`}
                    onClick={() => state.page > 1 && state.setPage(state.page - 1)}
                    // Not `disabled`: on the first page the button would drop the focus it was just pressed with.
                    aria-disabled={state.page === 1 || undefined}
                    aria-label="Previous page"
                >
                    <Icon name="chevronRight" className="rotate-180" />
                </button>
                {pageNumbers(state.page, state.pages).map((n, i) =>
                    n === 'gap' ? (
                        <span key={`gap-${i}`} className="px-1 text-fg-subtle">
                            …
                        </span>
                    ) : (
                        <button
                            key={n}
                            type="button"
                            onClick={() => state.setPage(n)}
                            aria-current={n === state.page ? 'page' : undefined}
                            className={`${button} ${n === state.page ? 'bg-surface-2 font-medium text-fg' : 'hover:bg-surface-2'}`}
                        >
                            {n}
                        </button>
                    ),
                )}
                <button
                    type="button"
                    className={`${button} not-off:hover:bg-surface-2`}
                    onClick={() => state.page < state.pages && state.setPage(state.page + 1)}
                    aria-disabled={state.page === state.pages || undefined}
                    aria-label="Next page"
                >
                    <Icon name="chevronRight" />
                </button>
            </div>

            <div className="ml-auto flex flex-wrap items-center gap-3">
                <label className="flex items-center gap-2">
                    Rows
                    <select
                        className={cn(pill, 'w-auto')}
                        value={state.size}
                        onChange={(event) => state.setSize(Number(event.target.value))}
                    >
                        {PAGE_SIZES.map((size) => (
                            <option key={size} value={size}>
                                {size}
                            </option>
                        ))}
                    </select>
                </label>
                {state.pages > 2 && (
                    <form onSubmit={go} className="flex items-center gap-2">
                        <label htmlFor={jumpId}>Page</label>
                        <input
                            id={jumpId}
                            type="number"
                            min={1}
                            max={state.pages}
                            inputMode="numeric"
                            placeholder={String(state.page)}
                            value={jump}
                            onChange={(event) => setJump(event.target.value)}
                            className={cn(pill, 'w-20')}
                        />
                        <span className="text-fg-subtle">of {state.pages}</span>
                    </form>
                )}
            </div>
        </nav>
    );
}
