import type { RefObject } from 'react';

import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import Menu, { MenuChoice, MenuSeparator } from '@/components/ui/Menu';
import ColumnsMenu from '@/components/ui/list/ColumnsMenu';
import type { ColumnChoice } from '@/components/ui/list/ColumnsMenu';
import FilterPopover from '@/components/ui/list/FilterPopover';
import type { ListGrouping } from '@/components/ui/list/types';
import { describeFilter, searchHint } from '@/lib/list';
import type { Query } from '@/lib/list';
import { cn } from '@/lib/utils';

export default function Toolbar<T>({
    root,
    label,
    compact,
    choice,
    rows,
    counted,
    query,
    onQuery,
    groupings,
    sorting,
    summary,
}: {
    root: RefObject<HTMLDivElement | null>;
    label: string;
    compact: boolean;
    choice: ColumnChoice<T>;
    rows: T[];
    counted: boolean;
    query: Query;
    onQuery: (change: Partial<Query>) => void;
    groupings: ListGrouping<T>[];
    /** Offers sorting here, because not every sortable column has a heading to click. */
    sorting: boolean;
    summary: string;
}) {
    const { columns, views, pickable } = choice;
    const searchable = columns.some((column) => column.searchable);
    const filterable = columns.filter((column) => column.filter);
    const sortable = columns.filter((column) => column.sortable);
    const hint = searchHint(columns);
    const grouping = groupings.find((candidate) => candidate.id === query.group);
    const [first] = query.sort;
    const chips = filterable.filter((column) => query.filters[column.id] !== undefined);
    // A removed chip takes the focus with it, so it goes back to where filters are made.
    const refocus = (selector: string) =>
        requestAnimationFrame(() => root.current?.querySelector<HTMLElement>(selector)?.focus());
    const trigger = (icon: IconName, text: string) => (
        <>
            <Icon name={icon} />
            <span className={cn(compact && 'sr-only')}>{text}</span>
        </>
    );
    const square = compact ? 'min-w-11 px-3' : undefined;

    return (
        <div ref={root} role="group" aria-label={`Find and arrange: ${label}`} className="space-y-3">
            <div className="flex flex-wrap items-center gap-2">
                {searchable && (
                    <div className={cn('relative min-w-0', compact ? 'basis-full' : 'max-w-sm flex-1 basis-56')}>
                        <Icon
                            name="search"
                            className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-fg-subtle"
                        />
                        <input
                            data-list-search
                            type="text"
                            inputMode="search"
                            enterKeyHint="search"
                            autoComplete="off"
                            spellCheck={false}
                            aria-label={`Search ${label}`}
                            title={hint}
                            placeholder={`${hint}…`}
                            className="input px-9 placeholder-shown:text-ellipsis pointer-coarse:text-base"
                            value={query.q}
                            onChange={(event) => onQuery({ q: event.target.value })}
                            onKeyDown={(event) => {
                                if (event.key !== 'Escape' || query.q === '') return;
                                event.stopPropagation();
                                onQuery({ q: '' });
                            }}
                        />
                        {query.q !== '' && (
                            <button
                                type="button"
                                aria-label="Clear the search"
                                onClick={() => {
                                    onQuery({ q: '' });
                                    refocus('[data-list-search]');
                                }}
                                className="tap absolute top-1/2 right-0.5 -translate-y-1/2 justify-center rounded-lg p-2 text-fg-muted hover:text-fg"
                            >
                                <Icon name="close" size={14} />
                            </button>
                        )}
                    </div>
                )}
                {filterable.length > 0 && (
                    <FilterPopover
                        columns={filterable}
                        rows={rows}
                        counted={counted}
                        filters={query.filters}
                        onChange={(filters) => onQuery({ filters })}
                    />
                )}
                {groupings.length > 0 && (
                    <Menu
                        label={grouping ? `Group, by ${grouping.label}` : 'Group'}
                        align="start"
                        className={square}
                        trigger={trigger('group', grouping ? `Group: ${grouping.label}` : 'Group')}
                    >
                        {() => (
                            <MenuChoice
                                label="Group by"
                                value={query.group ?? ''}
                                options={[
                                    { value: '', label: 'Nothing' },
                                    ...groupings.map(({ id, label: name }) => ({ value: id, label: name })),
                                ]}
                                onChange={(group) => onQuery({ group: group || null })}
                            />
                        )}
                    </Menu>
                )}
                {sorting && sortable.length > 0 && (
                    <Menu label="Sort" align="start" className={square} trigger={trigger('sort', 'Sort')}>
                        {() => (
                            <>
                                <MenuChoice
                                    label="Sort by"
                                    value={first?.id ?? ''}
                                    options={[
                                        { value: '', label: 'As listed' },
                                        ...sortable.map((column) => ({ value: column.id, label: column.label })),
                                    ]}
                                    onChange={(id) => onQuery({ sort: id ? [{ id, desc: first?.desc ?? false }] : [] })}
                                />
                                {first && (
                                    <>
                                        <MenuSeparator />
                                        <MenuChoice
                                            label="Direction"
                                            value={first.desc ? 'desc' : 'asc'}
                                            options={[
                                                { value: 'asc', label: 'Ascending' },
                                                { value: 'desc', label: 'Descending' },
                                            ]}
                                            onChange={(way) =>
                                                onQuery({ sort: [{ id: first.id, desc: way === 'desc' }] })
                                            }
                                        />
                                    </>
                                )}
                            </>
                        )}
                    </Menu>
                )}
                {(pickable || views.length > 1) && <ColumnsMenu {...choice} compact={compact} />}
                <p className="ml-auto text-sm text-fg-muted tabular-nums">{summary}</p>
            </div>

            {chips.length > 0 && (
                <div className="flex flex-wrap items-center gap-2">
                    {chips.map((column) => {
                        const words = `${column.label}: ${describeFilter(column.filter!, query.filters[column.id])}`;
                        return (
                            <button
                                key={column.id}
                                type="button"
                                aria-label={`Remove the filter ${words}`}
                                onClick={() => {
                                    const { [column.id]: _, ...others } = query.filters;
                                    onQuery({ filters: others });
                                    refocus('[data-list-filter]');
                                }}
                                className="tap max-w-full gap-1.5 rounded-full border border-line-strong bg-surface py-0.5 pr-2 pl-3 text-xs/5 hover:bg-hover"
                            >
                                <span className="min-w-0 truncate" title={words}>
                                    {words}
                                </span>
                                <Icon name="close" size={12} className="text-fg-muted" />
                            </button>
                        );
                    })}
                    <button
                        type="button"
                        onClick={() => {
                            onQuery({ filters: {} });
                            refocus('[data-list-filter]');
                        }}
                        className="tap rounded-full px-2 py-0.5 text-xs/5 text-fg-muted hover:text-fg"
                    >
                        Clear all
                    </button>
                </div>
            )}
        </div>
    );
}
