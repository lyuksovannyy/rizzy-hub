import type { ReactNode } from 'react';

import type { IconName } from '@/components/ui/Icon';
import type { Field, Group, Grouping, PageSize, Query, ServerPage, Sort } from '@/lib/list';
import type { TimeForm } from '@/lib/time';

export type View = 'table' | 'rows' | 'cards';

export interface Column<T> extends Field<T> {
    /** How the value looks. By default: text, tags for a list, a relative time for a date, yes or no. */
    cell?: (row: T) => ReactNode;
    /** On the column that names the row: that name in plain text, where `value` alone doesn't tell rows apart. */
    name?: (row: T) => string;
    /** `required` can't be hidden, `optIn` starts hidden. The first required column names the row. */
    visibility?: 'required' | 'default' | 'optIn';
    /** On a phone, and in rows and cards: the name, the line under it, behind Details, or left out. Also which columns a narrow table gives up first. */
    mobile?: 'primary' | 'secondary' | 'detail' | 'hidden';
    align?: 'start' | 'end';
    /** Hostnames, addresses, paths, images. */
    mono?: boolean;
    /** Keeps short values on one line. */
    nowrap?: boolean;
    /** How a date without a `cell` is told; relative by default. */
    time?: TimeForm;
}

export interface ListGrouping<T> extends Grouping<T> {
    /**
     * Columns that only repeat the group's name, hidden while this grouping is active. By default the
     * column with the grouping's own id. Give `[]` when that column says more than the header does.
     */
    hides?: string[];
    /** Draws a group's name in its header, such as with an icon; `label` stays its name everywhere else. */
    title?: (group: Group) => ReactNode;
    /** Shown at the end of a group's header, or under its name where there is no room: a note or an error about the whole group. */
    detail?: (group: Group) => ReactNode;
    /** The way to the group's own page. It stays beside the group's name. */
    link?: (group: Group) => ReactNode;
}

export interface RowAction {
    label: string;
    icon?: IconName;
    onSelect?: () => void;
    /** Goes to a page instead of calling `onSelect`. */
    href?: string;
    /** With `href`: another site, in a new tab. */
    external?: boolean;
    /** Destructive: drawn in red and moved to the end of the menu. */
    danger?: boolean;
    /** Asks this first, with the label as the button that agrees. */
    confirm?: string;
    /** A quieter second line in the menu. */
    hint?: string;
    /** Why it can't be used right now; disables it and is shown with it. */
    reason?: string | null;
}

export interface RowActions {
    /** The one action used most, visible on the row. On a phone it leads the menu. */
    primary?: RowAction | null;
    menu?: (RowAction | null | false | undefined)[];
}

export type Source<T> =
    /** The whole list; search, filters, grouping, sorting and paging happen in the browser. */
    | { kind: 'client'; rows: T[] }
    /**
     * One page of it. Every change goes to the URL and asks the server for the props in `only`;
     * the handler reads the same `{id}.q`, `{id}.f.*`, `{id}.sort`, `{id}.group`, `{id}.page` and `{id}.size`.
     * With `onChange` the page asks instead, and sets `loading` until the answer is in.
     */
    | ({ kind: 'server'; only: string[]; onChange?: (query: Query) => void } & ServerPage<T>);

export interface DataListProps<T> {
    /** Unique on the page. Names the URL parameters and the stored preferences, so don't rename it. */
    id: string;
    /** What the list holds, as a heading would say it: "Hosts". */
    label: string;
    /** One and many: `['host', 'hosts']`. */
    noun?: [string, string];
    rowId: (row: T) => string;
    columns: Column<T>[];
    source: Source<T>;
    groupings?: ListGrouping<T>[];
    initial?: { sort?: Sort[]; group?: string | null; size?: PageSize; view?: View };
    /**
     * The rows' order is the data (S3 priority): no sorting or grouping. `onMove` gets the row's new
     * place, counted from 0 in the whole list; moving is off while a search or filter hides rows.
     */
    order?: { label?: string; onMove?: (row: T, to: number) => void };
    /** The first is the default. A phone shows `table` as rows. */
    views?: View[];
    /** Draws a card its own way; `actions` is the row's button and menu, `group` the grouping whose header says it already. */
    renderCard?: (row: T, actions: ReactNode, group: string | null) => ReactNode;
    /** With `renderCard`: the primary action is a button on the card, instead of the first line of its menu. */
    cardPrimary?: boolean;
    /** Where the row's name leads: its own page, or with `https://` another site, in a new tab. */
    href?: (row: T) => string | null;
    actions?: (row: T) => RowActions;
    /** A status such as `removing` while something is being done to the row: shown by its name, and its actions wait. */
    pending?: (row: T) => string | null;
    /** Detail that opens under the row: a log, a form, long values. */
    expand?: (row: T) => ReactNode;
    /** Rows that start open, until the reader closes them. */
    openInitially?: (row: T) => boolean;
    /** The page's own controls, at the end of the toolbar. Always shown. */
    toolbar?: ReactNode;
    /** Nothing to show yet. A refresh keeps its rows and leaves this off. */
    loading?: boolean;
    /** What went wrong and what to do about it, above whatever rows there are. */
    error?: ReactNode;
    /** An EmptyState for a list that has nothing in it at all. */
    empty: ReactNode;
}
