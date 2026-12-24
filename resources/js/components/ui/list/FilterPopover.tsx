import { useId } from 'react';
import type { ReactNode } from 'react';

import { buttonVariants } from '@/components/ui/base/button';
import { Checkbox } from '@/components/ui/base/checkbox';
import { Popover, PopoverClose, PopoverContent, PopoverTrigger } from '@/components/ui/base/popover';
import Icon from '@/components/ui/Icon';
import Segmented from '@/components/ui/Segmented';
import type { Column } from '@/components/ui/list/types';
import { cleanFilter, optionsFor } from '@/lib/list';
import type { FilterValue, Query, Range } from '@/lib/list';

/** Every filterable column in one panel. Changes apply at once; the chips below the toolbar show them. */
export default function FilterPopover<T>({
    columns,
    rows,
    counted,
    filters,
    onChange,
}: {
    columns: Column<T>[];
    /** Where undeclared options and their counts come from. */
    rows: T[];
    /** Whether `rows` is the whole list, so the counts mean something. */
    counted: boolean;
    filters: Query['filters'];
    onChange: (filters: Query['filters']) => void;
}) {
    const active = Object.keys(filters).length;
    const set = (column: Column<T>, value: unknown) => {
        const { [column.id]: _, ...others } = filters;
        const clean = cleanFilter(column.filter!, value);
        onChange(clean === null ? others : { ...others, [column.id]: clean });
    };

    return (
        <Popover>
            <PopoverTrigger
                data-list-filter
                className={buttonVariants({ variant: 'secondary' })}
                aria-label={active > 0 ? `Filter, ${active} active` : 'Filter'}
            >
                <Icon name="filter" />
                Filter
                {active > 0 && (
                    <span className="rounded-full bg-surface-2 px-1.5 text-xs/5 tabular-nums">{active}</span>
                )}
            </PopoverTrigger>
            <PopoverContent aria-label="Filters" className="space-y-4">
                {columns.map((column) => (
                    <FilterField
                        key={column.id}
                        column={column}
                        rows={rows}
                        counted={counted}
                        value={filters[column.id]}
                        onChange={(value) => set(column, value)}
                    />
                ))}
                <div className="flex items-center justify-between gap-2 border-t border-line pt-3">
                    <button
                        type="button"
                        className="btn-ghost"
                        aria-disabled={active === 0 || undefined}
                        onClick={() => onChange({})}
                    >
                        Clear all
                    </button>
                    <PopoverClose className="btn">Done</PopoverClose>
                </div>
            </PopoverContent>
        </Popover>
    );
}

function FilterField<T>({
    column,
    rows,
    counted,
    value,
    onChange,
}: {
    column: Column<T>;
    rows: T[];
    counted: boolean;
    value: FilterValue | undefined;
    onChange: (value: unknown) => void;
}) {
    const id = useId();
    const filter = column.filter!;

    switch (filter.kind) {
        case 'text':
            return (
                <label className="block">
                    <span className="label">{column.label}</span>
                    <input
                        className="input"
                        value={typeof value === 'string' ? value : ''}
                        placeholder="Contains…"
                        onChange={(event) => onChange(event.target.value)}
                    />
                </label>
            );
        case 'select':
            return (
                <label className="block">
                    <span className="label">{column.label}</span>
                    <select
                        className="input"
                        value={typeof value === 'string' ? value : ''}
                        onChange={(event) => onChange(event.target.value)}
                    >
                        <option value="">Any</option>
                        {optionsFor(rows, column).map((option) => (
                            <option key={option.value} value={option.value}>
                                {option.label}
                                {counted && ` (${option.count})`}
                            </option>
                        ))}
                    </select>
                </label>
            );
        case 'multi': {
            const chosen = Array.isArray(value) ? value : [];
            const options = optionsFor(rows, column);
            if (options.length === 0) return null;
            return (
                <Fieldset label={column.label}>
                    <div className="-mx-2 max-h-52 overflow-y-auto overscroll-contain">
                        {options.map((option) => (
                            <label
                                key={option.value}
                                className="tap-line flex cursor-pointer items-center gap-2.5 rounded-lg px-2 py-1 hover:bg-hover"
                            >
                                <Checkbox
                                    checked={chosen.includes(option.value)}
                                    onCheckedChange={(checked) =>
                                        onChange(
                                            checked
                                                ? [...chosen, option.value]
                                                : chosen.filter((other) => other !== option.value),
                                        )
                                    }
                                />
                                <span className="min-w-0 flex-1 wrap-anywhere">{option.label}</span>
                                {counted && <span className="text-xs text-fg-muted tabular-nums">{option.count}</span>}
                            </label>
                        ))}
                    </div>
                </Fieldset>
            );
        }
        case 'boolean': {
            const { yes = 'Yes', no = 'No' } = filter;
            return (
                <Fieldset label={column.label}>
                    <Segmented
                        label={column.label}
                        value={value === undefined ? 'any' : value ? 'yes' : 'no'}
                        options={[
                            { value: 'any', label: 'Any' },
                            { value: 'yes', label: yes },
                            { value: 'no', label: no },
                        ]}
                        onChange={(next) => onChange(next === 'any' ? null : next === 'yes')}
                    />
                </Fieldset>
            );
        }
        case 'date':
        case 'number': {
            const range: Range = typeof value === 'object' && !Array.isArray(value) ? value : {};
            const end = (name: 'from' | 'to', label: string) => (
                <label htmlFor={`${id}-${name}`} className="min-w-0 flex-1 space-y-1">
                    <span className="block text-xs text-fg-muted">{label}</span>
                    <input
                        id={`${id}-${name}`}
                        type={filter.kind}
                        step={filter.kind === 'number' ? 'any' : undefined}
                        className="input px-2"
                        value={range[name] ?? ''}
                        onChange={(event) => onChange({ ...range, [name]: event.target.value })}
                    />
                </label>
            );
            const unit = filter.kind === 'number' && filter.unit ? ` (${filter.unit})` : '';
            return (
                <Fieldset label={column.label + unit}>
                    <div className="flex gap-2">
                        {end('from', 'From')}
                        {end('to', 'To')}
                    </div>
                </Fieldset>
            );
        }
    }
}

function Fieldset({ label, children }: { label: string; children: ReactNode }) {
    return (
        <fieldset className="min-w-0">
            <legend className="label">{label}</legend>
            {children}
        </fieldset>
    );
}
