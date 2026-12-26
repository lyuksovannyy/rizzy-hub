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
    /** What the search box calls it, when it looks through something else than `label` says. */
    searchLabel?: string;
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
    /** The first and last of those on this page, counted from 1; both 0 when there are none. */
    from: number;
    to: number;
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

/** "Search host, target or proxy": what the search box of a list looks through. */
export function searchHint<T>(fields: Field<T>[]): string {
    const names = fields
        .filter((field) => field.searchable)
        // "Host" in the middle of a sentence is "host"; "DNS name" stays.
        .map(
            ({ searchLabel, label }) =>
                searchLabel ?? label.replace(/^\p{Lu}(?=\p{Ll})/u, (letter) => letter.toLowerCase()),
        );
    const words = [...new Set(names)];
    if (words.length > 4) return `Search ${words.slice(0, 4).join(', ')} and more`;
    const last = words.pop();
    return `Search ${words.length > 0 ? `${words.join(', ')} or ` : ''}${last ?? ''}`.trim();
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

/** Which of a section's rows go on which page. */
interface Piece {
    page: number;
    from: number;
    to: number;
}

/**
 * Lays sections out on pages of `size` rows. A section without rows stays with the row before it. One
 * the reader has `grown` opens where its header is: the page takes its rows on top of its own.
 */
function layOut(sections: { key: string; rows: number }[], size: number, grown: readonly string[]) {
    let page = 1;
    let used = 0;
    const placed = sections.map(({ key, rows }) => {
        const pieces: Piece[] = [];
        const done = () => pieces.at(-1)?.to ?? 0;
        const take = (count: number) => {
            if (count === 0) return;
            const from = done();
            pieces.push({ page, from, to: from + count });
            used += count;
        };
        const here = page;
        const room = size - used;
        if (grown.includes(key)) take(Math.min(rows, room >= PAGE_SIZES[0] ? room : size));
        for (let left = rows - done(); left > 0; left = rows - done()) {
            if (used >= size) {
                page += 1;
                used = 0;
            }
            take(Math.min(left, size - used));
        }
        return { page: pieces[0]?.page ?? here, pieces };
    });
    return { placed, pages: page };
}

/**
 * One page of a client list: filter, group, sort, then page. A group that runs over a page break
 * repeats its header; a folded one takes no room, so no page is ever just headers. `grown` names the
 * groups the reader opened on the page they are reading, which must not send them to another one.
 */
export function arrange<T>(
    rows: T[],
    spec: Spec<T>,
    query: Query,
    folded: Folded = {},
    grown: readonly string[] = [],
): Arranged<T> {
    const place = new Map(rows.map((row, index) => [row, index]));
    const matching = filterRows(rows, spec.fields, query);
    const sorted = spec.order ? matching : sortRows(matching, spec.fields, query.sort);
    const grouping = spec.order ? undefined : spec.groupings?.find((candidate) => candidate.id === query.group);
    const line = (row: T): Line<T> => ({ kind: 'row', row, index: place.get(row) ?? -1 });

    if (!grouping) {
        const pages = pageCount(sorted.length, query.size);
        const page = clampPage(query.page, pages);
        const lines = sorted.slice((page - 1) * query.size, page * query.size).map(line);
        return {
            lines,
            groups: [],
            matched: sorted.length,
            paged: sorted.length,
            ...span((page - 1) * query.size, lines.length),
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

    const { placed, pages } = layOut(
        sections.map(({ key, shown }) => ({ key, rows: shown.length })),
        query.size,
        grown,
    );
    const page = clampPage(query.page, pages);

    const groups: Group[] = [];
    const lines: Line<T>[] = [];
    let before = 0;
    let here = 0;
    let paged = 0;
    sections.forEach(({ key, all, collapsed, shown }, index) => {
        const { page: first, pieces } = placed[index];
        const group: Group = {
            key,
            label: groupLabel(grouping, key),
            count: all.length,
            collapsed,
            page: first,
        };
        groups.push(group);
        paged += shown.length;
        for (const piece of pieces) if (piece.page < page) before += piece.to - piece.from;

        const mine = pieces.filter((piece) => piece.page === page);
        if (mine.length > 0 || (shown.length === 0 && first === page)) {
            const from = mine[0]?.from ?? 0;
            const cut = shown.slice(from, mine.at(-1)?.to ?? 0);
            here += cut.length;
            lines.push({ kind: 'group', group, continued: from > 0 }, ...cut.map(line));
        }
    });

    return { lines, groups, matched: sorted.length, paged, ...span(before, here), page, pages };
}

const span = (before: number, count: number) =>
    count === 0 ? { from: 0, to: 0 } : { from: before + 1, to: before + count };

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
    const before = (page - 1) * query.size;
    const grouping = spec.groupings?.find((candidate) => candidate.id === query.group);
    const base = { matched: answer.total, paged: answer.total, ...span(before, answer.rows.length), page, pages };
    const line = (row: T, index: number): Line<T> => ({ kind: 'row', row, index: before + index });
    if (!grouping) return { ...base, groups: [], lines: answer.rows.map(line) };

    const here = new Map<string, Line<T>[]>();
    answer.rows.forEach((row, index) => {
        const key = grouping.key(row);
        here.set(key, [...(here.get(key) ?? []), line(row, index)]);
    });

    const totals: { key: string; label?: string; count: number }[] = (answer.groups ?? []).filter(
        ({ count }) => count > 0 || !isNarrowed(query),
    );
    for (const [key, lines] of here) {
        if (!totals.some((group) => group.key === key)) totals.push({ key, count: lines.length });
    }
    if (!isNarrowed(query)) keepEmptyIn(totals, grouping);

    let start = 0;
    const groups: Group[] = [];
    const lines: Line<T>[] = [];
    for (const { key, count, label } of totals) {
        const group: Group = {
            key,
            label: label ?? groupLabel(grouping, key),
            count,
            collapsed: isFolded(grouping, key, folded),
            // Without rows it stays with the row before it, as in `layOut`.
            page: clampPage(count > 0 ? Math.floor(start / query.size) + 1 : Math.ceil(start / query.size), pages),
        };
        const continued = answer.groups !== undefined && start < before;
        start += count;
        groups.push(group);

        const mine = here.get(key);
        if (!mine && (count > 0 || group.page !== page)) continue;
        lines.push({ kind: 'group', group, continued: continued && !!mine });
        if (mine && !group.collapsed) lines.push(...mine);
    }

    return { ...base, groups, lines };
}

/** Adds the declared `keepEmpty` groups a server had no rows for, each before the next declared one. */
function keepEmptyIn<T>(totals: { key: string; count: number }[], grouping: Grouping<T>) {
    const declared = grouping.groups ?? [];
    declared.forEach(({ key, keepEmpty }, index) => {
        if (!keepEmpty || totals.some((group) => group.key === key)) return;
        const next = totals.findIndex((group) => {
            const place = declared.findIndex((other) => other.key === group.key);
            return place === -1 || place > index;
        });
        totals.splice(next === -1 ? totals.length : next, 0, { key, count: 0 });
    });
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

/* ---- Columns that do not fit ---- */

const ROOM = { hidden: 0, detail: 1, secondary: 2, primary: 3 };

/**
 * The columns a table may move behind a row's details when it is too narrow, the first to go first:
 * what a phone would show least, from the end; what the reader turned on themselves goes last.
 */
export function givingWay<C extends { id: string; visibility?: string; mobile?: keyof typeof ROOM }>(
    columns: C[],
    chosen: Record<string, boolean>,
): C[] {
    const worth = (column: C) => (chosen[column.id] ? 4 : ROOM[column.mobile ?? 'detail']);
    return columns
        .filter((column) => column.visibility !== 'required')
        .reverse()
        .sort((a, b) => worth(a) - worth(b));
}

/** What a table gave up to fit its list. */
export interface Fit {
    /** How early text wraps, a step of `WIDTHS`. The first thing a table gives up. */
    wrap: number;
    /** The columns in its rows' details, the first to go first. */
    tucked: string[];
    /** Not even the columns that must stay fit, so there is no table. */
    crowded: boolean;
    /** What the table needed each time it gave something up, so that returns only when there is room. */
    needs: number[];
}

/** How many characters a text keeps on one line before it may wrap, step by step. The row's name gives way last. */
export const WIDTHS = [
    { name: 40, other: 40 },
    { name: 40, other: 28 },
    { name: 32, other: 22 },
    { name: 28, other: 20 },
    { name: 20, other: 20 },
];

export const roomy: Fit = { wrap: 0, tucked: [], crowded: false, needs: [] };

/**
 * One step towards a table that fits; the same object once there is nothing left to do. What is in
 * use stays: taking it away would close it and lose the focus. Then the table is too wide for a while.
 */
export function nextFit(
    fit: Fit,
    {
        room,
        needed,
        spare,
        inUse,
    }: {
        room: number;
        /** The width of the table with these columns; null while none is drawn. */
        needed: number | null;
        /** The columns that may go, the first to go first. */
        spare: string[];
        /** The columns the reader is working in; '' stands for any other place in the table. */
        inUse: string[];
    },
): Fit {
    const { wrap, tucked, crowded, needs } = fit;
    if (needed !== null && needed > room + 1) {
        if (wrap < WIDTHS.length - 1) return { ...fit, wrap: wrap + 1, needs: [...needs, needed] };
        const next = spare.find((id) => !tucked.includes(id) && !inUse.includes(id));
        if (next !== undefined) return { wrap, tucked: [...tucked, next], crowded, needs: [...needs, needed] };
        return crowded || inUse.length > 0 ? fit : { wrap, tucked, crowded: true, needs: [...needs, needed] };
    }
    if (needs.length === 0 || room < needs[needs.length - 1]) return fit;
    const before = needs.slice(0, -1);
    if (crowded) return { ...fit, crowded: false, needs: before };
    if (tucked.length > 0) return { ...fit, tucked: tucked.slice(0, -1), needs: before };
    return { ...fit, wrap: wrap - 1, needs: before };
}

/** The row that took the place of a removed one: the next that is still there, else the one before. */
export function successor(removed: string, before: string[], now: string[]): string | undefined {
    const at = before.indexOf(removed);
    return [...before.slice(at + 1), ...before.slice(0, Math.max(at, 0)).reverse()].find((id) => now.includes(id));
}
