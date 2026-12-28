import { Fragment, useId } from 'react';
import type { CSSProperties, ReactNode } from 'react';

import Icon from '@/components/ui/Icon';
import { ColumnFilter } from '@/components/ui/list/FilterPopover';
import type { Filtering } from '@/components/ui/list/FilterPopover';
import GroupHeader from '@/components/ui/list/GroupHeader';
import { ActionCell, Cell, ExpandButton, NameCell, nameOf, OrderCell, Values } from '@/components/ui/list/cells';
import type { RowParts } from '@/components/ui/list/cells';
import { sectionsOf } from '@/components/ui/list/sections';
import type { Column, ListGrouping } from '@/components/ui/list/types';
import { WIDTHS } from '@/lib/list';
import type { Line, Sort } from '@/lib/list';
import { cn } from '@/lib/utils';

/** The rows as a native table; every group is its own tbody. */
export default function TableView<T>({
    label,
    lines,
    parts,
    sort,
    onSort,
    filtering,
    none,
    grouping,
    onFold,
    fades,
    regrouped = false,
    wrap = 0,
}: {
    label: string;
    lines: Line<T>[];
    parts: RowParts<T>;
    sort: Sort[];
    onSort: (id: string, add: boolean) => void;
    /** Puts a filter in the headings of the columns that have one. */
    filtering?: Filtering<T>;
    /** Shown under the headings when nothing matches, so the filter that did it stays where it is. */
    none?: ReactNode;
    grouping?: ListGrouping<T>;
    onFold: (key: string, folded: boolean) => void;
    /** Whether this group was just opened, so its rows fade in. */
    fades: (key: string) => boolean;
    /** The rows were just put in other groups, so they fade in where they are now. */
    regrouped?: boolean;
    /** How early text wraps, a step of `WIDTHS`. */
    wrap?: number;
}) {
    const base = useId();
    const { columns, order, expand, tucked = [] } = parts;
    const opens = expand !== undefined || tucked.length > 0;
    const ends = parts.actions !== undefined;
    const span = columns.length + (order ? 1 : 0) + (opens ? 1 : 0) + (ends ? 1 : 0);

    return (
        <div data-list-table data-roomy={wrap < WIDTHS.length - 1 || undefined} className="@container overflow-x-auto">
            {/* Beside the sidebar on a small laptop, tighter cells keep the row's actions in view. */}
            <table className="data-table @max-3xl:[&_td]:px-2.5 @max-3xl:[&_th]:px-2.5" aria-label={label}>
                <thead>
                    <tr>
                        {opens && (
                            <th scope="col" className="w-px pr-0">
                                <span className="sr-only">Details</span>
                            </th>
                        )}
                        {order && (
                            <th scope="col" className="w-px whitespace-nowrap">
                                {order.label ?? 'Order'}
                            </th>
                        )}
                        {columns.map((column) => (
                            <HeaderCell
                                key={column.id}
                                column={column}
                                sort={sort}
                                onSort={column.sortable && !order ? onSort : undefined}
                                filtering={column.filter && filtering}
                            />
                        ))}
                        {ends && (
                            <th scope="col" className="w-px">
                                <span className="sr-only">Actions</span>
                            </th>
                        )}
                    </tr>
                </thead>
                {none && (
                    <tbody>
                        <tr>
                            <td colSpan={span} className="p-0!">
                                {none}
                            </td>
                        </tr>
                    </tbody>
                )}
                {sectionsOf(lines).map(({ header, rows }) => (
                    <tbody
                        key={header?.group.key ?? ''}
                        className={cn(regrouped && 'animate-fade motion-reduce:animate-none')}
                    >
                        {header && (
                            <tr className="bg-surface">
                                <th scope="rowgroup" colSpan={span} className="py-1.5">
                                    <GroupHeader
                                        group={header.group}
                                        continued={header.continued}
                                        title={grouping?.title?.(header.group)}
                                        detail={grouping?.detail?.(header.group)}
                                        link={grouping?.link?.(header.group)}
                                        onFold={onFold}
                                    />
                                </th>
                            </tr>
                        )}
                        {rows.map(({ row, index }) => {
                            const id = parts.rowId(row);
                            const open = opens && parts.isOpen(row);
                            return (
                                <Fragment key={id}>
                                    <tr
                                        data-row={id}
                                        className={cn(
                                            'hover:bg-hover',
                                            parts.marked === id && 'bg-hover',
                                            header && fades(header.group.key) && 'animate-fade',
                                        )}
                                    >
                                        {opens && (
                                            <td className="py-1.5 pr-0">
                                                <ExpandButton
                                                    open={open}
                                                    controls={`${base}-${id}`}
                                                    name={nameOf(parts.name, row)}
                                                    onToggle={() => parts.onToggle(row)}
                                                />
                                            </td>
                                        )}
                                        {order && (
                                            <td className="whitespace-nowrap">
                                                <OrderCell parts={parts} row={row} index={index} />
                                            </td>
                                        )}
                                        {columns.map((column) => (
                                            <td
                                                key={column.id}
                                                data-column={column.id}
                                                className={cn(
                                                    column.align === 'end' && 'text-right',
                                                    // A line may break at a <wbr> even here.
                                                    column.nowrap && 'whitespace-nowrap [&_wbr]:hidden',
                                                    column.mono && column.id !== parts.name.id && 'font-mono',
                                                )}
                                            >
                                                <div
                                                    className="tap-links cell-room"
                                                    style={roomFor(
                                                        column,
                                                        row,
                                                        WIDTHS[wrap][column.id === parts.name.id ? 'name' : 'other'],
                                                    )}
                                                >
                                                    {column.id === parts.name.id ? (
                                                        <NameCell parts={parts} row={row} />
                                                    ) : (
                                                        <Cell column={column} row={row} />
                                                    )}
                                                </div>
                                            </td>
                                        ))}
                                        {ends && (
                                            <td className="py-1.5 text-right whitespace-nowrap">
                                                <ActionCell parts={parts} row={row} />
                                            </td>
                                        )}
                                    </tr>
                                    {open && (
                                        <tr id={`${base}-${id}`}>
                                            <td colSpan={span} className="border-t-0! bg-surface">
                                                {/* As wide as the table, never wider: a long log line must not cost it its columns. */}
                                                <div
                                                    className={cn(
                                                        'w-0 min-w-full space-y-3',
                                                        parts.wasToggled(id) && 'animate-fade',
                                                    )}
                                                >
                                                    {tucked.length > 0 && (
                                                        <div className="pl-11">
                                                            <Values columns={tucked} row={row} />
                                                        </div>
                                                    )}
                                                    {expand?.(row)}
                                                </div>
                                            </td>
                                        </tr>
                                    )}
                                </Fragment>
                            );
                        })}
                    </tbody>
                ))}
            </table>
        </div>
    );
}

/**
 * Text wraps, but not into a tower of single words: a cell keeps room for its text or for `most`
 * characters, or one long value would take the width that the names beside it need. When a table
 * can't give every column 20 characters, the least important one leaves.
 */
function roomFor<T>(column: Column<T>, row: T, most: number): CSSProperties | undefined {
    const value = column.nowrap ? null : column.value(row);
    const text = Array.isArray(value) ? value.join(', ') : value;
    if (typeof text !== 'string') return undefined;
    if (most <= 20) return { '--room': `${Math.min(text.length, most)}ch` } as CSSProperties;
    // A letter is narrower than the digit `ch` stands for, and a cell of the page's own may start with an icon.
    const length = Math.ceil(text.length * (column.mono ? 1 : 0.88)) + (column.cell ? 4 : 0);
    return { '--room': `${Math.min(length, most)}ch` } as CSSProperties;
}

function HeaderCell<T>({
    column,
    sort,
    onSort,
    filtering,
}: {
    column: Column<T>;
    sort: Sort[];
    onSort?: (id: string, add: boolean) => void;
    filtering?: Filtering<T>;
}) {
    const place = sort.findIndex((entry) => entry.id === column.id);
    const current = onSort && place !== -1 ? sort[place] : null;
    const end = column.align === 'end';

    return (
        <th
            scope="col"
            data-column={column.id}
            // Read out with every cell of the column, so without the names of the buttons in it.
            aria-label={column.label}
            // ARIA allows one sorted column at a time; the others say it with their number.
            aria-sort={current && place === 0 ? (current.desc ? 'descending' : 'ascending') : undefined}
            className={cn('whitespace-nowrap', (onSort || filtering) && 'py-1!', end && 'text-right')}
        >
            {/* What is not the label sits on the inner side, so a right-aligned one lines up with its numbers. */}
            <span className={cn('flex items-center gap-0.5', end && 'flex-row-reverse')}>
                {onSort ? (
                    <button
                        type="button"
                        title="Shift-click to sort by several columns"
                        onClick={(event) => onSort(column.id, event.shiftKey)}
                        className={cn(
                            'tap gap-1 py-1 hover:bg-hover hover:text-fg',
                            end ? '-mr-2 flex-row-reverse pr-2 pl-1' : '-ml-2 pr-1 pl-2',
                            current && 'text-fg',
                        )}
                    >
                        {column.label}
                        {current && <Icon name={current.desc ? 'down' : 'up'} size={12} />}
                        {sort.length > 1 && current && <span className="tabular-nums">{place + 1}</span>}
                    </button>
                ) : (
                    column.label
                )}
                {filtering && <ColumnFilter column={column} {...filtering} />}
            </span>
        </th>
    );
}
