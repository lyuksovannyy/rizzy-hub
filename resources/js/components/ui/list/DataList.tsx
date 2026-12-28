import { useEffect, useLayoutEffect, useRef, useState } from 'react';

import Pagination from '@/components/ui/Pagination';
import Icon from '@/components/ui/Icon';
import Skeleton from '@/components/ui/Skeleton';
import type { ColumnChoice } from '@/components/ui/list/ColumnsMenu';
import type { Filtering } from '@/components/ui/list/FilterPopover';
import RowsView from '@/components/ui/list/RowsView';
import TableView from '@/components/ui/list/TableView';
import Toolbar from '@/components/ui/list/Toolbar';
import { nameOf } from '@/components/ui/list/cells';
import type { RowParts } from '@/components/ui/list/cells';
import type { Column, DataListProps, View } from '@/components/ui/list/types';
import { useColumnFit } from '@/components/ui/list/useColumnFit';
import { useFocusAfterRemoval } from '@/components/ui/list/useFocusAfterRemoval';
import { useRowMenu } from '@/components/ui/list/useRowMenu';
import { useListState } from '@/components/ui/list/useListState';
import { arrange, arrangeServer, givingWay, nextSort, PAGE_SIZES } from '@/lib/list';
import type { PageSize, Query, Spec } from '@/lib/list';
import { cn } from '@/lib/utils';

export type { Column, DataListProps, ListGrouping, RowAction, RowActions, Source, View } from './types';

/** Narrower than this and a table turns into rows. In rem, because larger text needs more room for the same table. */
const PHONE = 45;

const phoneWidth = () => PHONE * parseFloat(getComputedStyle(document.documentElement).fontSize);

/** A little longer than `--motion-base`, so the fade is over. */
const FADE = 300;

/** Whether the list itself is narrow, not the window: the sidebar and dialogs take room too. */
function useCompact() {
    const root = useRef<HTMLDivElement>(null);
    const [compact, setCompact] = useState(() => window.innerWidth < phoneWidth());

    useLayoutEffect(() => {
        const element = root.current;
        if (!element) return;
        const measure = () => element.clientWidth > 0 && setCompact(element.clientWidth < phoneWidth());
        measure();
        const observer = new ResizeObserver(measure);
        observer.observe(element);
        return () => observer.disconnect();
    }, []);

    return [root, compact] as const;
}

/**
 * Every list of records in the panel: search, filters, grouping, sorting, columns, paging, row
 * actions and all the empty, loading and error states. DESIGN.md has the rules and an example.
 */
export default function DataList<T>({
    id,
    label,
    noun = ['item', 'items'],
    rowId,
    columns,
    source,
    groupings = [],
    initial,
    order,
    views = ['table'],
    renderCard,
    cardPrimary,
    href,
    actions,
    pending,
    expand,
    openInitially,
    toolbar,
    loading = false,
    error,
    empty,
}: DataListProps<T>) {
    const [root, compact] = useCompact();
    const tools = useRef<HTMLDivElement>(null);
    const server = source.kind === 'server' ? source : null;
    const spec: Spec<T> = { fields: columns, groupings, initial, order: !!order, server: !!server };
    const state = useListState(
        id,
        spec,
        { columns: columns.map((column) => column.id), views, groupings: groupings.map((grouping) => grouping.id) },
        server,
    );
    const { query, setQuery, prefs, setPrefs, folded, fold, narrowed, failed } = state;

    /* What the reader opened or closed, by row and group id, so new data never closes or replays anything. */
    const [toggled, setToggled] = useState<Record<string, boolean>>({});
    /* The group or row opened a moment ago, or all of them after regrouping. Only then it fades in, not when new data arrives in it. */
    const [appearing, setAppearing] = useState<{ group?: string; row?: string; all?: boolean } | null>(null);
    /* Groups opened since the last search or regrouping. The page they were opened on makes room for them. */
    const [grown, setGrown] = useState<string[]>([]);

    const rows = source.rows;
    // Not memoized: pages write columns inline, so they are new on every render anyway.
    const page = server
        ? arrangeServer(state.settled ? server : { ...server, page: undefined }, spec, query, folded)
        : arrange(rows, spec, query, folded, grown);

    // Rows were deleted from the last page: the URL follows to the page that is shown.
    const waiting = loading || state.busy || !(state.settled || failed);
    useEffect(() => {
        if (!appearing || waiting) return;
        const timer = setTimeout(() => setAppearing(null), FADE);
        return () => clearTimeout(timer);
    }, [appearing, waiting]);
    useEffect(() => {
        if (!waiting && !failed && page.page !== query.page) setQuery({ page: page.page });
    }, [waiting, failed, page.page, query.page, setQuery]);

    const grouping = order ? undefined : groupings.find((candidate) => candidate.id === query.group);
    const repeated = (column: Column<T>) =>
        column.visibility !== 'required' &&
        grouping !== undefined &&
        (grouping.hides ?? [grouping.id]).includes(column.id);
    const all = server ? server.total : rows.length;
    // The total of a narrowed server list doesn't say how long the list is.
    const long = all > PAGE_SIZES[0] || (server !== null && narrowed);
    // Once they are there they stay, so clearing a filter or removing a row doesn't pull the tools away.
    const [had, setHad] = useState({ toolbar: false, columns: false });
    const pickable = had.columns || (long && columns.some((column) => column.visibility === 'optIn'));
    // Without the menu nobody could undo a choice made in it, so a short list keeps to its own columns.
    const isShown = (column: Column<T>) =>
        column.visibility === 'required' ||
        ((pickable ? prefs.columns[column.id] : undefined) ?? column.visibility !== 'optIn');
    const name = columns.find((column) => column.visibility === 'required') ?? columns[0];
    const wanted = prefs.view as View | null;
    const view = wanted ?? initial?.view ?? views[0];

    // The total of a server list may still be that of the search just cleared.
    const nothing = all === 0 && !narrowed && !(server && (waiting || failed));
    const customised =
        Object.keys(prefs.columns).length > 0 || (wanted !== null && wanted !== (initial?.view ?? views[0]));
    const arranged = query.group !== (order ? null : (initial?.group ?? null));
    const hasToolbar = had.toolbar || long || narrowed || arranged || (views.length > 1 && !nothing);
    if (hasToolbar !== had.toolbar || pickable !== had.columns) setHad({ toolbar: hasToolbar, columns: pickable });

    const visible = columns.filter((column) => isShown(column) && !repeated(column));
    // The query the rows on screen answer: a change the reader made measures afresh, once it is in.
    const answered = useRef(query);
    if (!waiting) answered.current = query;
    const { wrap, tucked, crowded } = useColumnFit(
        root,
        JSON.stringify([visible.map((column) => column.id), answered.current]),
        givingWay(visible, prefs.columns).map((column) => column.id),
    );
    // When not even the columns that must stay fit beside the actions, it is drawn as on a phone.
    const stacked = compact || crowded;
    const shownView: View = stacked && view === 'table' ? 'rows' : view;
    const isTucked = (column: Column<T>) => shownView === 'table' && tucked.includes(column.id);
    // Stacked without a column menu, its details hold everything there is.
    const drawn = stacked && !pickable ? columns.filter((column) => !repeated(column)) : visible;

    const count = (n: number) => `${n} ${n === 1 ? noun[0] : noun[1]}`;
    const summary =
        narrowed && !server
            ? `${page.matched} of ${count(all)}`
            : narrowed
              ? `${count(page.matched)} found`
              : count(page.matched) + (page.paged < page.matched ? `, ${page.matched - page.paged} folded` : '');
    const announcement = useAnnouncement(narrowed ? summary : `${summary}, nothing filtered`, waiting, [
        query.q,
        query.filters,
    ]);

    const clear = () => {
        setQuery({ q: '', filters: {} });
        requestAnimationFrame(() => tools.current?.querySelector<HTMLElement>('input, button')?.focus());
    };

    const [moved, setMoved] = useState('');
    const pendingFocus = useRef<{ row: string; direction: string } | null>(null);
    // Moving a row moves its element, which drops the focus of the button that was just pressed.
    useLayoutEffect(() => {
        const pending = pendingFocus.current;
        if (!pending || (document.activeElement && document.activeElement !== document.body)) return;
        const element = [...(root.current?.querySelectorAll<HTMLElement>('[data-row]') ?? [])].find(
            (candidate) => candidate.dataset.row === pending.row,
        );
        // Without a table the moves are in the row's menu.
        element
            ?.querySelector<HTMLElement>(`[data-move="${pending.direction}"], [data-slot=dropdown-menu-trigger]`)
            ?.focus();
        pendingFocus.current = null;
    }, [rows, root]);

    useFocusAfterRemoval(root);

    const isOpen = (row: T) => toggled[rowId(row)] ?? openInitially?.(row) ?? false;
    const parts: RowParts<T> = {
        columns: drawn.filter((column) => !isTucked(column)),
        tucked: drawn.filter(isTucked),
        name,
        rowId,
        href,
        actions,
        pending,
        expand,
        isOpen,
        wasToggled: (row) => appearing?.row === row,
        onToggle: (row) => {
            setAppearing({ row: rowId(row) });
            setToggled((current) => ({ ...current, [rowId(row)]: !isOpen(row) }));
        },
        order: order && {
            label: order.label,
            total: all,
            blocked: narrowed,
            onMove:
                order.onMove &&
                ((row, to) => {
                    pendingFocus.current = { row: rowId(row), direction: to < rows.indexOf(row) ? 'up' : 'down' };
                    setMoved(`${nameOf(name, row)} is now number ${to + 1}`);
                    order.onMove?.(row, to);
                }),
        },
    };

    const rowMenu = useRowMenu(parts, page.lines);
    parts.marked = rowMenu.marked;

    const onFold = (key: string, collapsed: boolean) => {
        setAppearing(collapsed ? null : { group: key });
        fold(key, collapsed);
        if (server) return;
        // Folding a group that began on an earlier page takes the reader back to its header.
        const others = grown.filter((other) => other !== key);
        const next = collapsed ? others : [...others, key];
        setGrown(next);
        const after = arrange(rows, spec, query, { ...folded, [key]: collapsed }, next);
        const start = after.groups.find((group) => group.key === key)?.page ?? 1;
        if (start !== query.page) setQuery({ page: start });
    };
    const fades = (key: string) => appearing?.group === key;

    const toPage = (next: number) => {
        setAppearing(null);
        setQuery({ page: next });
        // Start reading the new page at its top.
        if ((root.current?.getBoundingClientRect().top ?? 0) < 0) root.current?.scrollIntoView({ block: 'start' });
    };

    const change = (part: Partial<Query>) => {
        setAppearing(part.group === undefined ? null : { all: true });
        setGrown([]);
        setMoved('');
        setQuery(part);
    };
    const filtering: Filtering<T> = {
        rows,
        counted: !server,
        filters: query.filters,
        onChange: (filters) => change({ filters }),
    };
    const choice: ColumnChoice<T> = {
        columns,
        isShown,
        repeated,
        tucked: isTucked,
        onShow: (column, shown) =>
            setPrefs((current) => ({ ...current, columns: { ...current.columns, [column.id]: shown } })),
        customised,
        onReset: () => setPrefs((current) => ({ ...current, columns: {}, view: null })),
        pickable,
        fixed: shownView === 'cards' && renderCard !== undefined,
        views,
        view,
        onView: (next) => setPrefs((current) => ({ ...current, view: next })),
    };
    // An answer on its way may well have rows, so it is too early to say that none match.
    const none = waiting ? (
        <Loading label={label} />
    ) : (
        <div className="flex flex-col items-center gap-3 py-8 text-center text-sm">
            <p>No {noun[1]} match.</p>
            <button type="button" className="btn-ghost" onClick={clear}>
                Clear search and filters
            </button>
        </div>
    );

    const shared = {
        label,
        lines: page.lines,
        parts,
        grouping,
        onFold,
        fades,
        regrouped: !!appearing?.all && !waiting,
    };

    return (
        <div ref={root} tabIndex={-1} className="space-y-3 outline-none" aria-busy={waiting || undefined}>
            {(toolbar || (hasToolbar && !nothing)) && (
                <div className="flex flex-wrap items-start gap-2">
                    {hasToolbar && !nothing && (
                        <div className="min-w-0 flex-1 basis-80">
                            <Toolbar
                                root={tools}
                                label={label}
                                compact={compact}
                                choice={choice}
                                rows={rows}
                                counted={!server}
                                query={query}
                                onQuery={change}
                                groupings={order ? [] : groupings}
                                sorting={
                                    (shownView !== 'table' ||
                                        visible.some((column) => column.sortable && isTucked(column))) &&
                                    !order
                                }
                                // Neither the old total nor the old page is an answer to what was asked.
                                summary={failed ? '' : summary}
                            />
                        </div>
                    )}
                    {toolbar && <div className="ml-auto flex flex-wrap items-center gap-2">{toolbar}</div>}
                </div>
            )}

            {error && (
                <div
                    role="alert"
                    className="flex items-start gap-2 rounded-lg border border-danger/40 bg-danger/10 px-4 py-3 text-sm"
                >
                    <Icon name="warning" className="mt-0.5 text-danger" />
                    <div className="min-w-0 flex-1 wrap-anywhere">{error}</div>
                </div>
            )}

            {failed && (
                <div
                    role="alert"
                    className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg border border-danger/40 bg-danger/10 px-4 py-3 text-sm"
                >
                    <Icon name="warning" className="text-danger" />
                    <p className="min-w-0 flex-1 basis-60">
                        Could not load these {noun[1]}: the hub did not answer.
                        {rows.length > 0 && ' The rows below are from before the last change.'}
                    </p>
                    <button
                        type="button"
                        className="btn-ghost"
                        onClick={() => {
                            root.current?.focus();
                            state.retry();
                        }}
                    >
                        Try again
                    </button>
                </div>
            )}

            {loading && rows.length === 0 && page.lines.length === 0 ? (
                <div className="card p-0">
                    <Loading label={label} />
                </div>
            ) : nothing && page.lines.length === 0 ? (
                !error && empty
            ) : failed && page.lines.length === 0 ? null : page.lines.length === 0 && shownView !== 'table' ? (
                <div className="card p-0">{none}</div>
            ) : (
                <div
                    onContextMenu={rowMenu.onContextMenu}
                    className={cn(
                        // Held back a moment, so a quick answer never flickers.
                        'transition-opacity duration-(--motion-fast)',
                        state.busy && 'opacity-60 delay-300',
                        shownView !== 'cards' && 'card overflow-clip p-0',
                    )}
                >
                    {shownView === 'table' ? (
                        <TableView
                            {...shared}
                            wrap={wrap}
                            sort={query.sort}
                            onSort={(column, add) => change({ sort: nextSort(query.sort, column, add) })}
                            // A short list has no search box, but its headings filter all the same; the toolbar comes with the first filter.
                            filtering={!nothing && (hasToolbar || all > 1) ? filtering : undefined}
                            none={page.lines.length === 0 ? none : undefined}
                        />
                    ) : (
                        <RowsView
                            {...shared}
                            cards={shownView === 'cards'}
                            compact={compact}
                            renderCard={renderCard}
                            cardPrimary={cardPrimary}
                        />
                    )}
                </div>
            )}
            {rowMenu.menu}

            <Pagination
                label={label}
                place={page.pages > 1 && page.to > 0 && !failed ? `Rows ${page.from}–${page.to}` : ''}
                state={{
                    items: [],
                    total: page.paged,
                    page: page.page,
                    pages: page.pages,
                    size: query.size,
                    setPage: (next) => toPage(Math.min(Math.max(1, Math.round(next)), page.pages)),
                    setSize: (next) => {
                        const size = next as PageSize;
                        setPrefs((current) => ({ ...current, size }));
                        // The first visible row stays on screen.
                        setQuery({ size, page: Math.floor(Math.max(0, page.from - 1) / size) + 1 });
                    },
                }}
            />

            <p role="status" className="sr-only">
                {moved || announcement}
            </p>
        </div>
    );
}

/** Says `text` once `causes` changed and the answer is in, never because the data itself moved. */
function useAnnouncement(text: string, waiting: boolean, causes: [string, unknown]): string {
    const [said, setSaid] = useState('');
    const [q, filters] = causes;
    const seen = useRef(causes);
    const latest = useRef(text);
    latest.current = text;

    useEffect(() => {
        if (waiting || (seen.current[0] === q && seen.current[1] === filters)) return;
        const timer = setTimeout(() => {
            seen.current = [q, filters];
            setSaid(latest.current);
        }, 600);
        return () => clearTimeout(timer);
    }, [q, filters, waiting]);

    return said;
}

function Loading({ label }: { label: string }) {
    return (
        // Held back a moment, so a quick answer never flashes a skeleton.
        <div className="animate-fade divide-y divide-line [animation-delay:300ms]" role="status">
            <span className="sr-only">Loading {label}</span>
            {[52, 38, 60, 44, 50].map((width) => (
                <div key={width} className="flex h-11 items-center gap-4 px-4">
                    <div style={{ width: `${width}%` }}>
                        <Skeleton className="h-4" />
                    </div>
                    <Skeleton className="ml-auto h-4 w-16" />
                </div>
            ))}
        </div>
    );
}
