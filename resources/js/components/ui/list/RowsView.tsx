import { useId } from 'react';
import type { ReactNode } from 'react';

import GroupHeader from '@/components/ui/list/GroupHeader';
import { ActionCell, Cell, ExpandButton, NameCell, nameOf, OrderCell } from '@/components/ui/list/cells';
import type { RowParts } from '@/components/ui/list/cells';
import { sectionsOf } from '@/components/ui/list/sections';
import type { Column, ListGrouping } from '@/components/ui/list/types';
import type { Line } from '@/lib/list';
import { cn } from '@/lib/utils';

/** Where a column goes when there is no table: the name, the line under it, or behind Details. */
const roleOf = <T,>(column: Column<T>, name: Column<T>) =>
    column.id === name.id ? 'primary' : (column.mobile ?? 'detail');

/** The rows stacked, as a phone shows them, or as a grid of cards. */
export default function RowsView<T>({
    label,
    lines,
    parts,
    cards,
    compact,
    renderCard,
    grouping,
    onFold,
    fades,
}: {
    label: string;
    lines: Line<T>[];
    parts: RowParts<T>;
    cards: boolean;
    /** Too narrow for more than a menu beside the name. */
    compact: boolean;
    renderCard?: (row: T, actions: ReactNode) => ReactNode;
    grouping?: ListGrouping<T>;
    onFold: (key: string, folded: boolean) => void;
    fades: (key: string) => boolean;
}) {
    const card = (row: T, index: number) =>
        renderCard ? (
            renderCard(row, <ActionCell parts={parts} row={row} folded />)
        ) : (
            <Item parts={parts} row={row} index={index} compact card />
        );

    return (
        <div className={cn(cards && 'space-y-4')}>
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
                                detail={grouping?.detail?.(header.group)}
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
                                <li key={parts.rowId(row)} data-row={parts.rowId(row)} className="min-w-0">
                                    {cards ? (
                                        card(row, index)
                                    ) : (
                                        <Item parts={parts} row={row} index={index} compact={compact} />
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
    card = false,
}: {
    parts: RowParts<T>;
    row: T;
    index: number;
    compact: boolean;
    card?: boolean;
}) {
    const details = useId();
    const of = (role: string) => parts.columns.filter((column) => roleOf(column, parts.name) === role);
    const secondary = of('secondary');
    const detail = of('detail');
    const foldable = parts.expand !== undefined || (!card && detail.length > 0);
    const open = foldable && parts.isOpen(row);
    const values = detail.length > 0 && (
        <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5 text-sm [&_a]:relative [&_button]:relative">
            {detail.map((column) => (
                <div key={column.id} className="contents">
                    <dt className="text-fg-muted">{column.label}</dt>
                    <dd className={cn('min-w-0', column.mono && 'font-mono')}>
                        <Cell column={column} row={row} />
                    </dd>
                </div>
            ))}
        </dl>
    );

    return (
        <div className={cn('relative space-y-3', card ? 'card h-full' : 'px-4 py-2.5')}>
            <div className="flex items-start gap-2">
                <div className="min-w-0 flex-1 space-y-1 self-center text-sm">
                    {/* A stacked row's link reaches past its text for a full tap target; a card's covers the card. */}
                    <div className={cn('wrap-anywhere', !card && 'relative -my-3 py-3')}>
                        <NameCell parts={parts} row={row} stretch />
                    </div>
                    {secondary.length > 0 && (
                        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-fg-muted [&_a]:relative [&_button]:relative">
                            {secondary.map((column) => (
                                <span
                                    key={column.id}
                                    className={cn('min-w-0 wrap-anywhere', column.mono && 'font-mono')}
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
                    <ActionCell parts={parts} row={row} folded={compact} />
                </div>
            </div>
            {parts.order && (
                <div className="relative z-1 -my-1 text-sm">
                    <OrderCell parts={parts} row={row} index={index} />
                </div>
            )}
            {card && values}
            {open && (
                <div
                    id={details}
                    className={cn('relative z-1 space-y-3', parts.wasToggled(parts.rowId(row)) && 'animate-fade')}
                >
                    {!card && values}
                    {parts.expand?.(row)}
                </div>
            )}
        </div>
    );
}
