import { useId } from 'react';
import type { ReactNode } from 'react';

import GroupHeader from '@/components/ui/list/GroupHeader';
import { ActionCell, Cell, ExpandButton, hasMenu, NameCell, nameOf, Values } from '@/components/ui/list/cells';
import type { RowParts } from '@/components/ui/list/cells';
import { sectionsOf } from '@/components/ui/list/sections';
import type { Column, ListGrouping } from '@/components/ui/list/types';
import type { Line } from '@/lib/list';
import { cn } from '@/lib/utils';

/** Where a column goes when there is no table: the name, the line under it, or behind Details. */
const roleOf = <T,>(column: Column<T>, name: Column<T>) =>
    column.id === name.id ? 'primary' : (column.mobile ?? 'detail');

/**
 * The line under the name reads in one order in every row: the status, the date, then what is short, what
 * may be long, and an address last, on a line of its own.
 */
const placeOf = <T,>(column: Column<T>) =>
    column.mono
        ? 4
        : /^(status|state)$/.test(column.id)
          ? 0
          : column.filter?.kind === 'date'
            ? 1
            : column.nowrap
              ? 2
              : 3;

/** The rows stacked, as a phone shows them, or as a grid of cards. */
export default function RowsView<T>({
    label,
    lines,
    parts,
    cards,
    compact,
    renderCard,
    cardPrimary = false,
    grouping,
    onFold,
    fades,
    regrouped = false,
}: {
    label: string;
    lines: Line<T>[];
    parts: RowParts<T>;
    cards: boolean;
    /** Too narrow for more than a menu beside the name. */
    compact: boolean;
    renderCard?: (row: T, actions: ReactNode, group: string | null) => ReactNode;
    cardPrimary?: boolean;
    grouping?: ListGrouping<T>;
    onFold: (key: string, folded: boolean) => void;
    fades: (key: string) => boolean;
    /** The rows were just put in other groups, so they fade in where they are now. */
    regrouped?: boolean;
}) {
    const card = (row: T, index: number) =>
        renderCard ? (
            renderCard(row, <ActionCell parts={parts} row={row} folded={!cardPrimary} />, grouping?.id ?? null)
        ) : (
            <Item parts={parts} row={row} index={index} compact card />
        );

    // Rows without a menu leave its place empty, so the buttons beside it line up from row to row.
    const menus = lines.some((line) => line.kind === 'row' && hasMenu(parts, line.row));

    return (
        <div className={cn(cards && 'space-y-4', regrouped && 'animate-fade motion-reduce:animate-none')}>
            {sectionsOf(lines).map(({ header, rows }) => (
                <section
                    key={header?.group.key ?? ''}
                    aria-label={header?.group.label ?? label}
                    className={cn(cards ? 'space-y-3' : 'border-t border-line first:border-t-0')}
                >
                    {header && (
                        <div className={cn(!cards && 'bg-surface px-4 py-1.5')}>
                            <GroupHeader
                                group={header.group}
                                continued={header.continued}
                                title={grouping?.title?.(header.group)}
                                detail={grouping?.detail?.(header.group)}
                                link={grouping?.link?.(header.group)}
                                onFold={onFold}
                            />
                        </div>
                    )}
                    {rows.length > 0 && (
                        <ul
                            className={cn(
                                cards ? 'grid gap-3 sm:grid-cols-2 xl:grid-cols-3' : 'divide-y divide-line',
                                !cards && header && 'border-t border-line',
                                header && fades(header.group.key) && 'animate-fade',
                            )}
                        >
                            {rows.map(({ row, index }) => (
                                <li
                                    key={parts.rowId(row)}
                                    data-row={parts.rowId(row)}
                                    className={cn(
                                        'min-w-0',
                                        parts.marked === parts.rowId(row) &&
                                            (cards ? '*:border-line-strong' : 'bg-hover'),
                                    )}
                                >
                                    {cards ? (
                                        card(row, index)
                                    ) : (
                                        <Item parts={parts} row={row} index={index} compact={compact} menus={menus} />
                                    )}
                                </li>
                            ))}
                        </ul>
                    )}
                </section>
            ))}
        </div>
    );
}

function Item<T>({
    parts,
    row,
    index,
    compact,
    menus = false,
    card = false,
}: {
    parts: RowParts<T>;
    row: T;
    index: number;
    compact: boolean;
    /** Whether any row of the list has a menu. */
    menus?: boolean;
    card?: boolean;
}) {
    const details = useId();
    const of = (role: string) => parts.columns.filter((column) => roleOf(column, parts.name) === role);
    const secondary = of('secondary').sort((a, b) => placeOf(a) - placeOf(b));
    const detail = of('detail');
    const foldable = parts.expand !== undefined || (!card && detail.length > 0);
    const open = foldable && parts.isOpen(row);
    const values = detail.length > 0 && <Values columns={detail} row={row} />;

    return (
        <div
            className={cn(
                'relative space-y-3',
                card ? 'card h-full' : 'px-4 py-2.5',
                card && parts.href?.(row) && 'card-interactive',
            )}
        >
            <div className="flex items-start gap-2">
                {parts.order && (
                    <span className="min-w-4 shrink-0 text-sm text-fg-muted tabular-nums">
                        <span className="sr-only">{parts.order.label ?? 'Order'} </span>
                        {index + 1}
                    </span>
                )}
                <div className="min-w-0 flex-1 space-y-1 self-center text-sm">
                    {/* A stacked row's link reaches past its text for a full tap target; a card's covers the card. */}
                    <div className={cn('wrap-anywhere', !card && 'relative -mt-2.5 -mb-3.5 pt-2.5 pb-3.5')}>
                        <NameCell parts={parts} row={row} stretch />
                    </div>
                    {secondary.length > 0 && (
                        <div
                            className={cn(
                                'tap-links flex flex-wrap items-center gap-x-3 gap-y-1 text-fg-muted',
                                // Under a name that leads nowhere it has all of 44px, and ends with the row.
                                parts.href?.(row) ? 'tap-shared' : '[--tap-down:-0.625rem] [--tap-up:-0.875rem]',
                            )}
                        >
                            {secondary.map((column) => (
                                <span
                                    key={column.id}
                                    className={cn(
                                        'min-w-0 wrap-anywhere',
                                        column.mono && 'font-mono',
                                        column.mono && secondary.length > 1 && 'basis-full',
                                    )}
                                >
                                    <Cell column={column} row={row} />
                                </span>
                            ))}
                        </div>
                    )}
                </div>
                {/* Above a card's stretched link, so these stay the target. */}
                <div className="relative z-1 flex shrink-0 flex-wrap items-center justify-end">
                    {foldable && (
                        <ExpandButton
                            open={open}
                            controls={details}
                            name={nameOf(parts.name, row)}
                            onToggle={() => parts.onToggle(row)}
                        />
                    )}
                    <ActionCell parts={parts} row={row} folded={compact} index={index} />
                    {menus && !hasMenu(parts, row) && <span aria-hidden className="w-7 pointer-coarse:w-11" />}
                </div>
            </div>
            {card && values}
            {open && (
                <div
                    id={details}
                    data-row-details
                    className={cn('relative z-1 space-y-3', parts.wasToggled(parts.rowId(row)) && 'animate-fade')}
                >
                    {!card && values}
                    {parts.expand?.(row)}
                </div>
            )}
        </div>
    );
}
