import { Fragment, useId } from 'react';

import Icon from '@/components/ui/Icon';
import GroupHeader from '@/components/ui/list/GroupHeader';
import { ActionCell, Cell, ExpandButton, NameCell, nameOf, OrderCell } from '@/components/ui/list/cells';
import type { RowParts } from '@/components/ui/list/cells';
import { sectionsOf } from '@/components/ui/list/sections';
import type { Column, ListGrouping } from '@/components/ui/list/types';
import type { Line, Sort } from '@/lib/list';
import { cn } from '@/lib/utils';

/** The rows as a native table; every group is its own tbody. */
export default function TableView<T>({
    label,
    lines,
    parts,
    sort,
    onSort,
    grouping,
    onFold,
    fades,
}: {
    label: string;
    lines: Line<T>[];
    parts: RowParts<T>;
    sort: Sort[];
    onSort: (id: string, add: boolean) => void;
    grouping?: ListGrouping<T>;
    onFold: (key: string, folded: boolean) => void;
    /** Whether this group was just opened, so its rows fade in. */
    fades: (key: string) => boolean;
}) {
    const base = useId();
    const { columns, order, expand } = parts;
    const span = columns.length + (order ? 1 : 0) + (expand ? 1 : 0) + (parts.actions ? 1 : 0);

    return (
        <div className="@container overflow-x-auto">
            {/* Beside the sidebar on a small laptop, tighter cells keep the row's actions in view. */}
            <table className="data-table @max-3xl:[&_td]:px-2.5 @max-3xl:[&_th]:px-2.5" aria-label={label}>
                <thead>
                    <tr>
                        {expand && (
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
                            />
                        ))}
                        {parts.actions && (
                            <th scope="col" className="w-px">
                                <span className="sr-only">Actions</span>
                            </th>
                        )}
                    </tr>
                </thead>
                {sectionsOf(lines).map(({ header, rows }) => (
                    <tbody key={header?.group.key ?? ''}>
                        {header && (
                            <tr className="bg-surface">
                                <th scope="rowgroup" colSpan={span} className="py-1.5">
                                    <GroupHeader
                                        group={header.group}
                                        continued={header.continued}
                                        detail={grouping?.detail?.(header.group)}
                                        onFold={onFold}
                                    />
                                </th>
                            </tr>
                        )}
                        {rows.map(({ row, index }) => {
                            const id = parts.rowId(row);
                            const open = expand !== undefined && parts.isOpen(row);
                            return (
                                <Fragment key={id}>
                                    <tr
                                        data-row={id}
                                        className={cn(
                                            'hover:bg-hover',
                                            header && fades(header.group.key) && 'animate-fade',
                                        )}
                                    >
                                        {expand && (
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
                                                className={cn(
                                                    column.align === 'end' && 'text-right',
                                                    column.nowrap && 'whitespace-nowrap',
                                                    column.mono && column.id !== parts.name.id && 'font-mono',
                                                )}
                                            >
                                                {column.id === parts.name.id ? (
                                                    <div className="min-w-40 wrap-anywhere">
                                                        <NameCell parts={parts} row={row} />
                                                    </div>
                                                ) : (
                                                    <Cell column={column} row={row} />
                                                )}
                                            </td>
                                        ))}
                                        {parts.actions && (
                                            <td className="py-1.5 text-right whitespace-nowrap">
                                                <ActionCell parts={parts} row={row} />
                                            </td>
                                        )}
                                    </tr>
                                    {open && (
                                        <tr id={`${base}-${id}`}>
                                            <td colSpan={span} className="border-t-0! bg-surface">
                                                <div className={cn(parts.wasToggled(id) && 'animate-fade')}>
                                                    {expand(row)}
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

function HeaderCell<T>({
    column,
    sort,
    onSort,
}: {
    column: Column<T>;
    sort: Sort[];
    onSort?: (id: string, add: boolean) => void;
}) {
    const place = sort.findIndex((entry) => entry.id === column.id);
    const current = place === -1 ? null : sort[place];
    const end = column.align === 'end';
    if (!onSort) {
        return (
            <th scope="col" className={cn('whitespace-nowrap', end && 'text-right')}>
                {column.label}
            </th>
        );
    }

    return (
        <th
            scope="col"
            // ARIA allows one sorted column at a time; the others say it with their number.
            aria-sort={place === 0 ? (current?.desc ? 'descending' : 'ascending') : undefined}
            className={cn('py-1!', end && 'text-right')}
        >
            <button
                type="button"
                title="Shift-click to sort by several columns"
                onClick={(event) => onSort(column.id, event.shiftKey)}
                className={cn(
                    'tap group -mx-2 gap-1 px-2 py-1 whitespace-nowrap hover:bg-hover hover:text-fg',
                    // The arrow sits on the inner side, so a right-aligned label lines up with its numbers.
                    end && 'flex-row-reverse',
                    current && 'text-fg',
                )}
            >
                {column.label}
                <Icon
                    name={current ? (current.desc ? 'down' : 'up') : 'sort'}
                    size={12}
                    className={cn(!current && 'opacity-0 group-hover:opacity-60 group-focus-visible:opacity-60')}
                />
                {sort.length > 1 && current && <span className="tabular-nums">{place + 1}</span>}
            </button>
        </th>
    );
}
