/**
 * The list engine behind components/ui/list/DataList: filter, group, sort and page plain arrays,
 * and read the same state back from a URL or localStorage. No React and no DOM in here.
 */

export const PAGE_SIZES = [10, 25, 50, 100] as const;
export type PageSize = (typeof PAGE_SIZES)[number];
export const DEFAULT_SIZE: PageSize = 25;

export type Scalar = string | number | boolean | null | undefined;
/** A list (tags) matches a filter when any of its items does. */
export type CellValue = Scalar | readonly string[];

export interface Option {
    value: string;
    label: string;
}

export type Filter =
    | { kind: 'text' }
    /** One of a set. Without `options` they are the values found in the rows. */
    | { kind: 'select'; options?: Option[] }
    /** Any of a set. */
    | { kind: 'multi'; options?: Option[] }
    | { kind: 'boolean'; yes?: string; no?: string }
    /** Whole days in the reader's time zone, both ends included. */
    | { kind: 'date' }
    | { kind: 'number'; unit?: string };

export interface Range {
    from?: string;
    to?: string;
}
export type FilterValue = string | string[] | boolean | Range;

export interface Field<T> {
    id: string;
    label: string;
    /** What the column is filtered, searched and sorted by. */
    value: (row: T) => CellValue;
    filter?: Filter;
    /** In the search box's reach. Give a function when people type something other than `value`. */
    searchable?: boolean | ((row: T) => string);
    sortable?: boolean;
    /** Sorts by this instead of `value`, e.g. a status by how bad it is. */
    sortValue?: (row: T) => Scalar;
}

export interface GroupDef {
    key: string;
    label: string;
    /** Folded until the reader opens it. */
    collapsed?: boolean;
    /** Keeps its header with no rows in it, e.g. an account whose zones could not be read. */
    keepEmpty?: boolean;
}

export interface Grouping<T> {
    id: string;
    label: string;
    /** The one group a row belongs to. */
    key: (row: T) => string;
    /** The groups in the order they are shown. Keys missing here follow, sorted by label. */
    groups?: GroupDef[];
    /** Names a key that `groups` doesn't. */
    format?: (key: string) => string;
}

export interface Sort {
    id: string;
    desc: boolean;
}

export interface Query {
    q: string;
    filters: Record<string, FilterValue>;
    sort: Sort[];
    group: string | null;
    page: number;
    size: PageSize;
}

export interface Prefs {
    /** Only the columns the reader changed, so a new default column still shows up. */
    columns: Record<string, boolean>;
    size: PageSize | null;
    view: string | null;
    /** Per grouping, only the groups the reader folded or opened. */
    collapsed: Record<string, Record<string, boolean>>;
}

/** What a list allows; everything read from outside is checked against it. */
export interface Spec<T> {
    fields: Field<T>[];
    groupings?: Grouping<T>[];
    initial?: { sort?: Sort[]; group?: string | null; size?: PageSize };
    /** The order of the rows is the data: no sorting, no grouping. */
    order?: boolean;
    /** The server pages, so the page size travels in the URL too. */
    server?: boolean;
}

export interface Group {
    key: string;
    label: string;
    /** Every matching row, not just the ones on this page. */
    count: number;
    collapsed: boolean;
    /** The page its header first appears on. */
    page: number;
}

export type Line<T> =
    | { kind: 'group'; group: Group; continued: boolean }
    /** `index` is the row's place in the array the list was given. */
    | { kind: 'row'; row: T; index: number };

export interface Arranged<T> {
    lines: Line<T>[];
    groups: Group[];
    /** Rows that match the search and filters. */
    matched: number;
    /** Rows that take up space on pages: `matched` without the members of folded groups. */
    paged: number;
    page: number;
    pages: number;
}

/* ---- Filtering ---- */

const fold = (text: string) => text.normalize('NFC').toLowerCase();

function texts(value: CellValue): string[] {
    if (value === null || value === undefined) return [];
    return Array.isArray(value) ? [...(value as readonly string[])] : [String(value as string | number | boolean)];
}

const isRange = (value: FilterValue): value is Range => typeof value === 'object' && !Array.isArray(value);

/** Midnight at the start of a `2026-12-24` day where the reader is, `plus` days later. */
function dayStart(day: string, plus = 0): number | null {
    const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day);
    if (!match) return null;
    const [year, month, date] = [Number(match[1]), Number(match[2]), Number(match[3])];
    const start = new Date(year, month - 1, date);
    if (start.getMonth() !== month - 1 || start.getDate() !== date) return null;
    return new Date(year, month - 1, date + plus).getTime();
}

const instant = (value: Scalar): number =>
    typeof value === 'number' ? value : typeof value === 'string' ? Date.parse(value) : NaN;

export function matchesFilter(filter: Filter, wanted: FilterValue, value: CellValue): boolean {
    switch (filter.kind) {
        case 'text':
            return texts(value).some((text) => typeof wanted === 'string' && fold(text).includes(fold(wanted)));
        case 'select':
            return typeof wanted === 'string' && texts(value).includes(wanted);
        case 'multi':
            return Array.isArray(wanted) && texts(value).some((text) => wanted.includes(text));
        case 'boolean':
            return Boolean(value) === wanted;
        case 'date': {
            if (!isRange(wanted)) return true;
            const at = instant(value as Scalar);
            if (Number.isNaN(at)) return false;
            const from = wanted.from ? dayStart(wanted.from) : null;
            const until = wanted.to ? dayStart(wanted.to, 1) : null;
            return (from === null || at >= from) && (until === null || at < until);
        }
        case 'number': {
            if (!isRange(wanted)) return true;
            if (value === null || value === undefined || value === '') return false;
            const number = Number(value);
            return (
                !Number.isNaN(number) &&
                (!wanted.from || number >= Number(wanted.from)) &&
                (!wanted.to || number <= Number(wanted.to))
            );
        }
    }
}

/** Every word of the search must appear somewhere in the row's searchable fields. */
function matchesSearch<T>(fields: Field<T>[], terms: string[], row: T): boolean {
    const haystack = fold(
        fields
            .filter((field) => field.searchable)
            .flatMap((field) =>
                typeof field.searchable === 'function' ? [field.searchable(row)] : texts(field.value(row)),
            )
            .join('\n'),
    );
    return terms.every((term) => haystack.includes(term));
}

/** Column filters narrow each other (AND); the choices inside one multi-select widen it (OR). */
export function filterRows<T>(rows: T[], fields: Field<T>[], query: Pick<Query, 'q' | 'filters'>): T[] {
    const terms = fold(query.q).split(/\s+/).filter(Boolean);
    const active = fields.filter((field) => field.filter && query.filters[field.id] !== undefined);
    if (terms.length === 0 && active.length === 0) return rows;

    return rows.filter(
        (row) =>
            matchesSearch(fields, terms, row) &&
            active.every((field) => matchesFilter(field.filter!, query.filters[field.id], field.value(row))),
    );
}

export const isNarrowed = (query: Pick<Query, 'q' | 'filters'>) =>
    query.q.trim() !== '' || Object.keys(query.filters).length > 0;

/**
 * The choices of a select or multi filter, with how many of `rows` have each: the declared ones, then
 * others found in the rows or already `chosen`, so a status nobody declared can still be picked.
 */
export function optionsFor<T>(rows: T[], field: Field<T>, chosen: string[] = []): (Option & { count: number })[] {
    const counts = new Map<string, number>();
    for (const row of rows) {
        for (const text of new Set(texts(field.value(row)))) counts.set(text, (counts.get(text) ?? 0) + 1);
    }
    const declared = field.filter && 'options' in field.filter ? (field.filter.options ?? []) : [];
    const known = new Set(declared.map((option) => option.value));
    const found = [...new Set([...counts.keys(), ...chosen])]
        .filter((value) => value !== '' && !known.has(value))
        .sort(collator.compare)
        .map((value) => ({ value, label: value }));

    return [...declared, ...found].map((option) => ({ ...option, count: counts.get(option.value) ?? 0 }));
}

/** A filter's value in words, for its chip. */
export function describeFilter(filter: Filter, value: FilterValue): string {
    if (typeof value === 'boolean') {
        const { yes = 'Yes', no = 'No' } = filter.kind === 'boolean' ? filter : {};
        return value ? yes : no;
    }
    if (isRange(value)) {
        const unit = filter.kind === 'number' && filter.unit ? ` ${filter.unit}` : '';
        if (value.from && value.to) return `${value.from} to ${value.to}${unit}`;
        return value.from ? `from ${value.from}${unit}` : `up to ${value.to}${unit}`;
    }
    const options = 'options' in filter ? (filter.options ?? []) : [];
    const label = (one: string) => options.find((option) => option.value === one)?.label ?? one;
    return Array.isArray(value) ? value.map(label).join(', ') : label(value);
}

/* ---- Sorting ---- */

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

function sortKey<T>(field: Field<T>, row: T): string | number | null {
    const value = field.sortValue ? field.sortValue(row) : field.value(row);
    if (value === null || value === undefined || value === '') return null;
    if (typeof value === 'boolean') return Number(value);
    if (typeof value === 'number') return value;
    if (field.filter?.kind === 'date' && !field.sortValue) {
        const at = instant(value as Scalar);
        return Number.isNaN(at) ? null : at;
    }
    return texts(value).join(' ') || null;
}

/** Stable, by several columns. Rows without a value come last in both directions. */
export function sortRows<T>(rows: T[], fields: Field<T>[], sort: Sort[]): T[] {
    const by = sort.flatMap(({ id, desc }) => {
        const field = fields.find((candidate) => candidate.id === id);
        return field ? [{ field, desc }] : [];
    });
    if (by.length === 0) return rows;

    return rows
        .map((row) => ({ row, keys: by.map(({ field }) => sortKey(field, row)) }))
        .sort((a, b) => {
            for (const [i, { desc }] of by.entries()) {
                const [x, y] = [a.keys[i], b.keys[i]];
                if (x === null || y === null) {
                    if (x === y) continue;
                    return x === null ? 1 : -1;
                }
                const order =
                    typeof x === 'number' && typeof y === 'number' ? x - y : collator.compare(String(x), String(y));
                if (order !== 0) return desc ? -order : order;
            }
            return 0;
        })
        .map(({ row }) => row);
}

/** A header click: ascending, descending, then off. `add` keeps the other columns in the sort. */
export function nextSort(sort: Sort[], id: string, add = false): Sort[] {
    const current = sort.find((entry) => entry.id === id);
    const next = !current ? { id, desc: false } : current.desc ? null : { id, desc: true };
    if (!add) return next ? [next] : [];
    if (!current) return [...sort, next!];
    return sort.flatMap((entry) => (entry.id !== id ? [entry] : next ? [next] : []));
}

/* ---- Grouping and paging ---- */

export const pageCount = (rows: number, size: number) => Math.max(1, Math.ceil(rows / size));

export const clampPage = (page: number, pages: number) =>
    Math.min(Math.max(1, Number.isFinite(page) ? Math.round(page) : 1), pages);

function groupLabel<T>(grouping: Grouping<T>, key: string): string {
    return (
        grouping.groups?.find((group) => group.key === key)?.label ??
        grouping.format?.(key) ??
        (key === '' ? 'Other' : key)
    );
}

type Folded = Record<string, boolean>;

const isFolded = <T>(grouping: Grouping<T>, key: string, folded: Folded) =>
    folded[key] ?? grouping.groups?.find((group) => group.key === key)?.collapsed ?? false;

/** Declared groups first, in their order, then the rest by label. */
function groupOrder<T>(grouping: Grouping<T>, found: Iterable<string>): string[] {
    const declared = (grouping.groups ?? []).map((group) => group.key);
    const rest = [...found].filter((key) => !declared.includes(key));
    rest.sort((a, b) => collator.compare(groupLabel(grouping, a), groupLabel(grouping, b)));
    return [...declared, ...rest];
}

/**
 * One page of a client list: filter, group, sort, then page. A group that runs over a page break
 * repeats its header; a folded one takes no room, so no page is ever just headers.
 */
export function arrange<T>(rows: T[], spec: Spec<T>, query: Query, folded: Folded = {}): Arranged<T> {
    const place = new Map(rows.map((row, index) => [row, index]));
    const matching = filterRows(rows, spec.fields, query);
    const sorted = spec.order ? matching : sortRows(matching, spec.fields, query.sort);
    const grouping = spec.order ? undefined : spec.groupings?.find((candidate) => candidate.id === query.group);
    const line = (row: T): Line<T> => ({ kind: 'row', row, index: place.get(row) ?? -1 });

    if (!grouping) {
        const pages = pageCount(sorted.length, query.size);
        const page = clampPage(query.page, pages);
        return {
            lines: sorted.slice((page - 1) * query.size, page * query.size).map(line),
            groups: [],
            matched: sorted.length,
            paged: sorted.length,
            page,
            pages,
        };
    }

    const members = new Map<string, T[]>();
    for (const row of sorted) {
        const key = grouping.key(row);
        const group = members.get(key);
        if (group) group.push(row);
        else members.set(key, [row]);
    }

    const narrowed = isNarrowed(query);
    const sections = groupOrder(grouping, members.keys()).flatMap((key) => {
        const all = members.get(key) ?? [];
        const keep = !narrowed && grouping.groups?.find((group) => group.key === key)?.keepEmpty;
        if (all.length === 0 && !keep) return [];
        const collapsed = isFolded(grouping, key, folded);
        return [{ key, all, collapsed, shown: collapsed ? [] : all }];
    });

    const paged = sections.reduce((sum, section) => sum + section.shown.length, 0);
    const pages = pageCount(paged, query.size);
    const page = clampPage(query.page, pages);
    const first = (page - 1) * query.size;
    const end = first + query.size;

    const groups: Group[] = [];
    const lines: Line<T>[] = [];
    let start = 0;
    for (const { key, all, collapsed, shown } of sections) {
        const group: Group = {
            key,
            label: groupLabel(grouping, key),
            count: all.length,
            collapsed,
            page: clampPage(Math.floor(start / query.size) + 1, pages),
        };
        groups.push(group);

        const here = shown.slice(Math.max(0, first - start), Math.max(0, end - start));
        if (here.length > 0 || (shown.length === 0 && group.page === page)) {
            lines.push({ kind: 'group', group, continued: start < first && here.length > 0 }, ...here.map(line));
        }
        start += shown.length;
    }

    return { lines, groups, matched: sorted.length, paged, page, pages };
}

export interface ServerPage<T> {
    /** Already filtered, sorted (by group first) and cut to one page. */
    rows: T[];
    /** Every row that matches. */
    total: number;
    /** Totals per group, in the order the rows come in. */
    groups?: { key: string; label?: string; count: number }[];
    /** The page the server answered with. Only needed when it moved an out-of-range one, but safe to always send. */
    page?: number;
}

/** The same shape for rows a server already paged. Folding only hides rows; the server's pages stay put. */
export function arrangeServer<T>(answer: ServerPage<T>, spec: Spec<T>, query: Query, folded: Folded = {}): Arranged<T> {
    const pages = pageCount(answer.total, query.size);
    const page = clampPage(answer.page ?? query.page, pages);
    const grouping = spec.groupings?.find((candidate) => candidate.id === query.group);
    const base = { matched: answer.total, paged: answer.total, page, pages };
    const line = (row: T, index: number): Line<T> => ({ kind: 'row', row, index: (page - 1) * query.size + index });
    if (!grouping) return { ...base, groups: [], lines: answer.rows.map(line) };

    const here = new Map<string, Line<T>[]>();
    answer.rows.forEach((row, index) => {
        const key = grouping.key(row);
        here.set(key, [...(here.get(key) ?? []), line(row, index)]);
    });

    let start = 0;
    const totals = answer.groups ?? [...here].map(([key, lines]) => ({ key, count: lines.length }));
    const groups = totals.map(({ key, count, label }: { key: string; count: number; label?: string }) => {
        const group = {
            key,
            label: label ?? groupLabel(grouping, key),
            count,
            collapsed: isFolded(grouping, key, folded),
            page: clampPage(Math.floor(start / query.size) + 1, pages),
            start,
        };
        start += count;
        return group;
    });

    return {
        ...base,
        groups,
        lines: [...here].flatMap(([key, rows]) => {
            const group = groups.find((candidate) => candidate.key === key) ?? {
                key,
                label: groupLabel(grouping, key),
                count: rows.length,
                collapsed: isFolded(grouping, key, folded),
                page,
                start: (page - 1) * query.size,
            };
            const header: Line<T> = {
                kind: 'group',
                group,
                continued: answer.groups !== undefined && group.start < (page - 1) * query.size,
            };
            return group.collapsed ? [header] : [header, ...rows];
        }),
    };
}

/* ---- State from outside ---- */

const isSize = (size: unknown): size is PageSize => (PAGE_SIZES as readonly unknown[]).includes(size);

/** What `initial` asks for, as far as the list allows it. */
export function initialQuery<T>(spec: Spec<T>, size?: PageSize | null): Query {
    return {
        q: '',
        filters: {},
        sort: spec.order ? [] : (spec.initial?.sort ?? []),
        group: spec.order ? null : (spec.initial?.group ?? null),
        page: 1,
        size: size ?? spec.initial?.size ?? DEFAULT_SIZE,
    };
}

/**
 * A filter value a person could have made with this filter, or null. A choice nobody declared is
 * kept: `optionsFor` offers those too, and one that no row has just matches nothing.
 */
export function cleanFilter(filter: Filter, value: unknown): FilterValue | null {
    const allowed = (one: unknown): one is string => typeof one === 'string' && one !== '';

    switch (filter.kind) {
        case 'text':
            return typeof value === 'string' && value.trim() !== '' ? value : null;
        case 'select':
            return allowed(value) ? value : null;
        case 'multi': {
            const chosen = Array.isArray(value) ? [...new Set(value.filter(allowed))] : [];
            return chosen.length > 0 ? chosen : null;
        }
        case 'boolean':
            return typeof value === 'boolean' ? value : null;
        case 'date':
        case 'number': {
            if (typeof value !== 'object' || value === null) return null;
            const valid = (end: unknown): end is string =>
                typeof end === 'string' &&
                end.trim() !== '' &&
                (filter.kind === 'date' ? dayStart(end) !== null : Number.isFinite(Number(end)));
            const { from, to } = value as Record<string, unknown>;
            const range: Range = { ...(valid(from) && { from }), ...(valid(to) && { to }) };
            return range.from || range.to ? range : null;
        }
    }
}

// Several values share one parameter, separated by commas; a comma inside a value is escaped.
const pack = (value: string) => value.replaceAll('%', '%25').replaceAll(',', '%2C');
const unpack = (value: string) => value.replaceAll('%2C', ',').replaceAll('%25', '%');

function encodeFilter(value: FilterValue): string {
    if (typeof value === 'boolean') return value ? 'yes' : 'no';
    if (Array.isArray(value)) return value.map(pack).join(',');
    return isRange(value) ? `${value.from ?? ''}..${value.to ?? ''}` : value;
}

function decodeFilter(filter: Filter, text: string): FilterValue | null {
    switch (filter.kind) {
        case 'multi':
            return cleanFilter(filter, text.split(',').map(unpack));
        case 'boolean':
            return text === 'yes' ? true : text === 'no' ? false : null;
        case 'date':
        case 'number': {
            const [from, to] = text.split('..');
            return cleanFilter(filter, { from, to });
        }
        default:
            return cleanFilter(filter, text);
    }
}

const encodeSort = (sort: Sort[]) => sort.map(({ id, desc }) => `${desc ? '-' : ''}${id}`).join(',') || 'none';

/**
 * The query in a URL, under names prefixed with the list's id: `hosts.q`, `hosts.f.reach=public,lan`,
 * `hosts.sort=-created,name`, `hosts.group`, `hosts.page` (and `hosts.size` for a server list).
 * Anything the list doesn't know, or that doesn't parse, falls back to the default.
 */
export function readQuery<T>(params: URLSearchParams, id: string, spec: Spec<T>, size?: PageSize | null): Query {
    const query = initialQuery(spec, size);
    query.q = params.get(`${id}.q`) ?? '';

    for (const field of spec.fields) {
        const text = params.get(`${id}.f.${field.id}`);
        const value = field.filter && text !== null ? decodeFilter(field.filter, text) : null;
        if (value !== null) query.filters[field.id] = value;
    }

    const sort = params.get(`${id}.sort`);
    if (sort !== null && !spec.order) {
        const wanted = sort.split(',').map((part) => ({ id: part.replace(/^-/, ''), desc: part.startsWith('-') }));
        const valid = wanted.filter(
            (entry, index) =>
                spec.fields.some((field) => field.id === entry.id && field.sortable) &&
                wanted.findIndex((other) => other.id === entry.id) === index,
        );
        if (sort === 'none') query.sort = [];
        else if (valid.length > 0) query.sort = valid;
    }

    const group = params.get(`${id}.group`);
    if (group !== null && !spec.order) {
        if (group === 'none') query.group = null;
        else if (spec.groupings?.some((grouping) => grouping.id === group)) query.group = group;
    }

    const page = Number(params.get(`${id}.page`));
    if (Number.isInteger(page) && page > 1) query.page = page;
    const asked = Number(params.get(`${id}.size`));
    if (spec.server && isSize(asked)) query.size = asked;

    return query;
}

/** Puts the query into `params` in place, leaving other lists' parameters alone and defaults out. */
export function writeQuery<T>(params: URLSearchParams, id: string, spec: Spec<T>, query: Query): void {
    // Collected first: deleting while iterating skips entries.
    const mine = [...params.keys()].filter((name) => name.startsWith(`${id}.`));
    for (const name of mine) params.delete(name);
    const initial = initialQuery(spec);

    if (query.q.trim() !== '') params.set(`${id}.q`, query.q);
    for (const [field, value] of Object.entries(query.filters)) params.set(`${id}.f.${field}`, encodeFilter(value));
    if (encodeSort(query.sort) !== encodeSort(initial.sort)) params.set(`${id}.sort`, encodeSort(query.sort));
    if (query.group !== initial.group) params.set(`${id}.group`, query.group ?? 'none');
    if (query.page > 1) params.set(`${id}.page`, String(query.page));
    if (spec.server && query.size !== initial.size) params.set(`${id}.size`, String(query.size));
}

/** What a URL asks of one list, written one way, so two URLs can be compared. */
export function askedIn<T>(params: URLSearchParams, id: string, spec: Spec<T>): string {
    const mine = new URLSearchParams();
    writeQuery(mine, id, spec, readQuery(params, id, spec));
    mine.sort();
    return mine.toString();
}

/** Whether choosing between the two filters took typing, so more of it may follow at once. */
export const isTyped = <T>(fields: Field<T>[], before: Query['filters'], after: Query['filters']) =>
    fields.some(
        ({ id, filter }) =>
            filter && ['text', 'number', 'date'].includes(filter.kind) && !Object.is(before[id], after[id]),
    );

/**
 * What an answer brings a server list. Answers can overtake each other, and one may belong to a query
 * the reader has already left: then `answer` gets the `shown` props in `only` back.
 */
export function receive(
    answer: { url: string; props: Record<string, unknown> },
    shown: Record<string, unknown>,
    only: string[],
    isAsked: (params: URLSearchParams) => boolean,
): 'nothing' | 'current' | 'stale' {
    const names = only.map((name) => name.split('.')[0]).filter((name) => name in shown);
    if (names.every((name) => answer.props[name] === shown[name])) return 'nothing';
    if (isAsked(new URL(answer.url, 'http://hub').searchParams)) return 'current';
    for (const name of names) answer.props[name] = shown[name];
    return 'stale';
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
    typeof value === 'object' && value !== null && !Array.isArray(value);

const flags = (value: unknown, keep: (key: string) => boolean): Record<string, boolean> =>
    isRecord(value)
        ? Object.fromEntries(
              Object.entries(value).filter(
                  (entry): entry is [string, boolean] => typeof entry[1] === 'boolean' && keep(entry[0]),
              ),
          )
        : {};

/** Stored preferences, minus whatever is damaged or no longer exists. `oldSize` is usePagination's own key. */
export function readPrefs(
    raw: string | null,
    oldSize: string | null,
    known: { columns: string[]; views: string[]; groupings: string[] },
): Prefs {
    let stored: unknown = null;
    try {
        stored = raw === null ? null : JSON.parse(raw);
    } catch {
        // Damaged storage reads as none.
    }
    const saved = isRecord(stored) ? stored : {};
    const size = isSize(saved.size) ? saved.size : Number(oldSize);
    const collapsed = isRecord(saved.collapsed) ? saved.collapsed : {};

    return {
        columns: flags(saved.columns, (id) => known.columns.includes(id)),
        size: isSize(size) ? size : null,
        view: typeof saved.view === 'string' && known.views.includes(saved.view) ? saved.view : null,
        collapsed: Object.fromEntries(
            known.groupings.filter((id) => id in collapsed).map((id) => [id, flags(collapsed[id], () => true)]),
        ),
    };
}
