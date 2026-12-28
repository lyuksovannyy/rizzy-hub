import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { TagBadge } from '@/components/ui/Badge';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import Icon from '@/components/ui/Icon';
import Menu, { MenuItem, MenuSeparator } from '@/components/ui/Menu';
import Status, { statusLabel } from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { turn } from '@/components/ui/turn';
import type { Column, RowAction, RowActions } from '@/components/ui/list/types';
import { confirm } from '@/lib/confirm';
import { describeFilter } from '@/lib/list';
import { formatTime, isTimestamp } from '@/lib/time';
import { cn } from '@/lib/utils';

/** What the list hands to whichever view draws its rows. */
export interface RowParts<T> {
    columns: Column<T>[];
    name: Column<T>;
    /** Columns a table had no room for; they are shown with the row's details. */
    tucked?: Column<T>[];
    rowId: (row: T) => string;
    href?: (row: T) => string | null;
    actions?: (row: T) => RowActions;
    pending?: (row: T) => string | null;
    expand?: (row: T) => ReactNode;
    isOpen: (row: T) => boolean;
    /** Whether the reader opened it a moment ago, so only then it fades in. */
    wasToggled: (id: string) => boolean;
    onToggle: (row: T) => void;
    /** The row whose menu is open at the pointer; it looks hovered until then. */
    marked?: string | null;
    order?: { label?: string; total: number; onMove?: (row: T, to: number) => void; blocked: boolean };
}

/** The row's name in plain text, for labels. */
export function nameOf<T>(name: Column<T>, row: T): string {
    if (name.name) return name.name(row);
    const value = name.value(row);
    if (isTimestamp(value)) return formatTime(value);
    return Array.isArray(value) ? value.join(', ') : String((value as string | number | boolean | null) ?? '');
}

export function Cell<T>({ column, row }: { column: Column<T>; row: T }) {
    if (column.cell) return column.cell(row);

    const value = column.value(row);
    if (value === null || value === undefined || value === '' || (Array.isArray(value) && value.length === 0)) {
        return (
            <span className="text-fg-subtle" aria-label="None">
                –
            </span>
        );
    }
    if (typeof value === 'object') {
        return (
            <span className="flex flex-wrap gap-1.5">
                {value.map((item) => (
                    <TagBadge key={item} name={item} />
                ))}
            </span>
        );
    }
    if (isTimestamp(value)) return <Time value={value} form={column.time} />;
    if (typeof value === 'boolean') return describeFilter(column.filter ?? { kind: 'boolean' }, value);
    if (typeof value === 'number') return <span className="tabular-nums">{value}</span>;
    return <Breakable>{column.filter ? describeFilter(column.filter, value) : value}</Breakable>;
}

/** Columns as a list of names and values, for a row's details. In a table they line up with the details of the page's own. */
export function Values<T>({ columns, row }: { columns: Column<T>[]; row: T }) {
    return (
        <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5 text-sm tap-links sm:grid-cols-[minmax(7rem,auto)_minmax(0,1fr)]">
            {columns.map((column) => (
                <div key={column.id} className="contents has-[dd_a]:*:pointer-coarse:py-3">
                    <dt className="text-fg-muted">{column.label}</dt>
                    <dd className={cn('min-w-0', column.mono && 'font-mono')}>
                        <Cell column={column} row={row} />
                    </dd>
                </div>
            ))}
        </dl>
    );
}

/** The naming cell, linked to the row's page when it has one. `stretch` widens its target to its positioned parent. */
export function NameCell<T>({ parts, row, stretch }: { parts: RowParts<T>; row: T; stretch?: boolean }) {
    const pending = parts.pending?.(row);
    const name = <NameLink parts={parts} row={row} stretch={stretch} />;
    if (!pending) return name;

    return (
        <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
            {name}
            <span role="status">
                <Status value={pending} variant="badge" />
            </span>
        </span>
    );
}

function NameLink<T>({ parts, row, stretch }: { parts: RowParts<T>; row: T; stretch?: boolean }) {
    const href = parts.href?.(row);
    const content = <Cell column={parts.name} row={row} />;
    const classes = cn('font-medium text-fg', parts.name.mono && 'font-mono');

    if (!href) return <span className={classes}>{content}</span>;

    const link = cn(
        classes,
        'decoration-fg-subtle underline-offset-4 hover:underline data-loading:underline',
        stretch && 'after:absolute after:inset-0',
    );
    return /^https?:/.test(href) ? (
        <a href={href} target="_blank" rel="noreferrer" data-stretched={stretch || undefined} className={link}>
            {content}
            <span className="sr-only"> (opens in a new tab)</span>
        </a>
    ) : (
        <Link href={href} data-stretched={stretch || undefined} className={link}>
            {content}
        </Link>
    );
}

async function run(action: RowAction) {
    if (action.confirm && !(await confirm(action.confirm, { action: action.label, danger: !!action.danger }))) return;
    action.onSelect?.();
}

function Item({ action, indent }: { action: RowAction; indent: boolean }) {
    return (
        <MenuItem
            icon={action.icon}
            indent={indent}
            danger={action.danger}
            hint={action.reason ?? action.hint}
            disabled={!!action.reason}
            href={action.href}
            external={action.external}
            onSelect={action.href ? undefined : () => void run(action)}
        >
            {action.label}
        </MenuItem>
    );
}

/** Moving a row, for its menu: where there is no table, two more buttons on every row would crowd its name. */
function moves<T>({ order }: RowParts<T>, row: T, index: number): RowAction[] {
    if (!order?.onMove) return [];
    const blocked = order.blocked ? 'Clear the search and filters first' : null;
    return [
        {
            label: 'Move up',
            icon: 'up',
            reason: blocked ?? (index === 0 ? 'Already the first' : null),
            onSelect: () => order.onMove?.(row, index - 1),
        },
        {
            label: 'Move down',
            icon: 'down',
            reason: blocked ?? (index === order.total - 1 ? 'Already the last' : null),
            onSelect: () => order.onMove?.(row, index + 1),
        },
    ];
}

/** Whether this row's actions, folded together, make a menu. */
export function hasMenu<T>(parts: RowParts<T>, row: T): boolean {
    if (parts.order?.onMove) return true;
    const given = parts.actions?.(row);
    return !!given && (!!given.primary || (given.menu ?? []).some((action) => !!action));
}

/** A row's actions as they can be used now: while something is done to the row, they all wait for it. */
function actionsOf<T>(parts: RowParts<T>, row: T, index?: number) {
    const placed = index === undefined ? [] : moves(parts, row, index);
    const given = parts.actions?.(row) ?? {};
    const pending = parts.pending?.(row);
    const wait = (action: RowAction): RowAction => (pending ? { ...action, reason: statusLabel(pending) } : action);

    return {
        primary: given.primary ? wait(given.primary) : null,
        rest: [...placed, ...(given.menu ?? []).filter((action) => !!action)].map(wait),
    };
}

/** What a row's menu lists, from its button and at the pointer: destructive ones last. */
export function ActionItems<T>({
    parts,
    row,
    folded = false,
    index,
    newTab,
}: {
    parts: RowParts<T>;
    row: T;
    /** The primary action is in the menu too, first. */
    folded?: boolean;
    /** The row's place: an ordered list's moves are in the menu too. */
    index?: number;
    /** Only at the pointer, where this menu takes the place of the browser's for a link. */
    newTab?: string | null;
}) {
    const { primary, rest } = actionsOf(parts, row, index);
    const items = folded && primary ? [primary, ...rest] : rest;
    const indent = !!newTab || items.some((action) => action.icon);
    const safe = items.filter((action) => !action.danger);
    const dangerous = items.filter((action) => action.danger);

    return (
        <>
            {newTab && (
                <>
                    <MenuItem icon="link" href={newTab} external>
                        Open in new tab
                    </MenuItem>
                    {items.length > 0 && <MenuSeparator />}
                </>
            )}
            {safe.map((action) => (
                <Item key={action.label} action={action} indent={indent} />
            ))}
            {safe.length > 0 && dangerous.length > 0 && <MenuSeparator />}
            {dangerous.map((action) => (
                <Item key={action.label} action={action} indent={indent} />
            ))}
        </>
    );
}

/**
 * One visible action and a menu for the rest. `folded` puts them all in the menu, and with the row's
 * `index` an ordered list's moves are in it too.
 */
export function ActionCell<T>({
    parts,
    row,
    folded = false,
    index,
}: {
    parts: RowParts<T>;
    row: T;
    folded?: boolean;
    index?: number;
}) {
    const { primary, rest } = actionsOf(parts, row, index);
    if (!primary && rest.length === 0) return null;

    return (
        <span className="inline-flex items-center justify-end gap-1">
            {primary && !folded && <PrimaryAction action={primary} name={nameOf(parts.name, row)} />}
            {(rest.length > 0 || (folded && primary)) && (
                <Menu label={`Actions for ${nameOf(parts.name, row)}`}>
                    {() => <ActionItems parts={parts} row={row} folded={folded} index={index} />}
                </Menu>
            )}
        </span>
    );
}

function PrimaryAction({ action, name }: { action: RowAction; name: string }) {
    const label = `${action.label}: ${name}`;
    if (action.external && action.href && !action.reason) {
        return (
            <a
                href={action.href}
                target="_blank"
                rel="noreferrer"
                aria-label={label}
                className="btn-ghost min-h-7 gap-1.5 px-3 py-1 text-[0.8125rem]/5"
            >
                {action.label}
                <Icon name="link" size={14} />
            </a>
        );
    }
    return (
        <Button
            type="button"
            variant={action.danger ? 'danger' : 'ghost'}
            size="sm"
            icon={action.icon}
            reason={action.reason}
            aria-label={label}
            {...(action.href && !action.reason ? { href: action.href } : { onClick: () => void run(action) })}
        >
            {action.label}
        </Button>
    );
}

/** The disclosure button of an expandable row. */
export function ExpandButton({
    open,
    controls,
    name,
    onToggle,
}: {
    open: boolean;
    controls: string;
    name: string;
    onToggle: () => void;
}) {
    return (
        <button
            type="button"
            aria-expanded={open}
            aria-controls={open ? controls : undefined}
            aria-label={`Details of ${name}`}
            onClick={onToggle}
            className="tap justify-center rounded-lg p-1.5 text-fg-muted hover:bg-hover hover:text-fg"
        >
            <Icon name="chevron" className={cn(turn, open && 'rotate-180')} />
        </button>
    );
}

/** The row's place, and the two buttons that change it. */
export function OrderCell<T>({ parts, row, index }: { parts: RowParts<T>; row: T; index: number }) {
    const { order } = parts;
    if (!order) return null;
    const name = nameOf(parts.name, row);
    const move = (to: number, direction: string, disabled: boolean) => (
        <button
            type="button"
            data-move={direction}
            aria-label={`Move ${name} ${direction}`}
            title={order.blocked ? 'Clear the search and filters to change the order' : undefined}
            // Not `disabled`: at the end of the list the button would drop the focus it was just pressed with.
            aria-disabled={disabled || undefined}
            onClick={() => !disabled && order.onMove?.(row, to)}
            className="tap justify-center rounded-md p-1.5 text-fg-muted off:cursor-not-allowed off:opacity-35 not-off:hover:bg-hover not-off:hover:text-fg"
        >
            <Icon name={direction === 'up' ? 'up' : 'down'} size={14} />
        </button>
    );

    return (
        <span className="inline-flex items-center gap-1">
            <span className="min-w-5 text-right text-fg-muted tabular-nums">{index + 1}</span>
            {order.onMove && (
                <>
                    {move(index - 1, 'up', order.blocked || index === 0)}
                    {move(index + 1, 'down', order.blocked || index === order.total - 1)}
                </>
            )}
        </span>
    );
}
