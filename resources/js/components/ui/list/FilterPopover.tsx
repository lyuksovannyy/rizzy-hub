import { useId, useState } from 'react';
import type { ReactNode } from 'react';

import { buttonVariants } from '@/components/ui/base/button';
import { Checkbox } from '@/components/ui/base/checkbox';
import { Popover, PopoverClose, PopoverContent, PopoverTrigger } from '@/components/ui/base/popover';
import { Sheet, SheetClose, SheetContent, SheetTitle, SheetTrigger } from '@/components/ui/base/sheet';
import Icon from '@/components/ui/Icon';
import Segmented from '@/components/ui/Segmented';
import SelectField from '@/components/ui/SelectField';
import type { Column } from '@/components/ui/list/types';
import { cleanFilter, describeFilter, optionsFor } from '@/lib/list';
import type { FilterValue, Query, Range } from '@/lib/list';
import { phoneQuery, useMedia } from '@/lib/media';
import { cn } from '@/lib/utils';

/** What every filter control needs, wherever it is drawn. */
export interface Filtering<T> {
    /** Where undeclared options and their counts come from. */
    rows: T[];
    /** Whether `rows` is the whole list, so the counts mean something. */
    counted: boolean;
    filters: Query['filters'];
    onChange: (filters: Query['filters']) => void;
}

/** More options than this get a box to find one in. */
const MANY = 8;

function changed<T>(filters: Query['filters'], column: Column<T>, value: unknown): Query['filters'] {
    const { [column.id]: _, ...others } = filters;
    const clean = cleanFilter(column.filter!, value);
    return clean === null ? others : { ...others, [column.id]: clean };
}

const clearClass = 'btn-ghost min-h-8 px-3 py-1 text-[0.8125rem]/5';
const doneClass = 'btn min-h-8 px-3 py-1 text-[0.8125rem]/5';

/**
 * Every filterable column in one panel beside its button, or in a sheet on a phone. Changes apply at
 * once; the chips below the toolbar show them.
 */
export default function FilterPopover<T>({ columns, ...filtering }: Filtering<T> & { columns: Column<T>[] }) {
    const phone = useMedia(phoneQuery);
    const { filters, onChange } = filtering;
    const active = Object.keys(filters).length;
    // Tall lists of choices sit side by side where there is room, so the panel stays short.
    const wide = columns.length > 2;
    const trigger = {
        'data-list-filter': true,
        className: buttonVariants({ variant: 'secondary' }),
        'aria-label': active > 0 ? `Filter, ${active} active` : 'Filter',
        children: (
            <>
                <Icon name="filter" />
                Filter
                {active > 0 && (
                    <span className="rounded-full bg-surface-2 px-1.5 text-xs/5 tabular-nums">{active}</span>
                )}
            </>
        ),
    };
    const fields = columns.map((column) => (
        <div key={column.id} className="break-inside-avoid pb-4 empty:hidden">
            <FilterField column={column} {...filtering} />
        </div>
    ));
    const clear = (
        <button
            type="button"
            className={clearClass}
            aria-disabled={active === 0 || undefined}
            onClick={() => onChange({})}
        >
            Clear all
        </button>
    );

    if (phone) {
        return (
            <Sheet>
                <SheetTrigger {...trigger} />
                <SheetContent className="flex flex-col overflow-hidden">
                    <SheetTitle className="px-4 pt-4 pb-3">Filters</SheetTitle>
                    <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4">{fields}</div>
                    <div className="flex items-center justify-between gap-2 border-t border-line px-4 pt-3 pb-[max(0.75rem,env(safe-area-inset-bottom))]">
                        {clear}
                        <SheetClose className={doneClass}>Done</SheetClose>
                    </div>
                </SheetContent>
            </Sheet>
        );
    }

    return (
        <Popover>
            <PopoverTrigger {...trigger} />
            <PopoverContent
                aria-label="Filters"
                className={cn(
                    'flex max-h-[min(30rem,var(--available-height))] flex-col overflow-hidden p-0',
                    wide && 'w-[36rem]',
                )}
            >
                <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
                    <div className={cn('px-4 pt-4', wide && 'columns-2 gap-6')}>{fields}</div>
                </div>
                <div className="flex items-center justify-between gap-2 border-t border-line px-4 py-2.5">
                    {clear}
                    <PopoverClose className={doneClass}>Done</PopoverClose>
                </div>
            </PopoverContent>
        </Popover>
    );
}

/** The funnel in a column's heading: that column's filter alone, opened where it applies. */
export function ColumnFilter<T>({ column, ...filtering }: Filtering<T> & { column: Column<T> }) {
    const { filters, onChange } = filtering;
    const value = filters[column.id];
    const active = value !== undefined;

    return (
        <Popover>
            <PopoverTrigger
                aria-label={
                    active
                        ? `Filter by ${column.label}, now ${describeFilter(column.filter!, value)}`
                        : `Filter by ${column.label}`
                }
                title={`Filter by ${column.label}`}
                className={cn(
                    'tap justify-center p-1.5',
                    active
                        ? 'bg-surface-2 text-accent-ink'
                        : 'text-fg-subtle hover:bg-hover hover:text-fg aria-expanded:bg-hover aria-expanded:text-fg',
                )}
            >
                <Icon name="filter" size={12} />
            </PopoverTrigger>
            <PopoverContent
                aria-label={`Filter by ${column.label}`}
                className="flex max-h-[min(24rem,var(--available-height))] w-64 flex-col overflow-hidden p-0 font-normal text-fg"
            >
                <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-3">
                    <FilterField column={column} {...filtering} />
                </div>
                <div className="flex items-center justify-between gap-2 border-t border-line px-3 py-2">
                    <button
                        type="button"
                        className={clearClass}
                        aria-disabled={!active || undefined}
                        onClick={() => onChange(changed(filters, column, null))}
                    >
                        Clear
                    </button>
                    <PopoverClose className={doneClass}>Done</PopoverClose>
                </div>
            </PopoverContent>
        </Popover>
    );
}

function FilterField<T>({ column, rows, counted, filters, onChange: onFilters }: Filtering<T> & { column: Column<T> }) {
    const id = useId();
    const value: FilterValue | undefined = filters[column.id];
    const onChange = (next: unknown) => onFilters(changed(filters, column, next));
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
                <SelectField
                    label={column.label}
                    value={typeof value === 'string' ? value : ''}
                    onChange={(event) => onChange(event.target.value)}
                    options={[
                        { value: '', label: 'Any' },
                        ...optionsFor(rows, column, typeof value === 'string' && value !== '' ? [value] : []).map(
                            (option) => ({
                                value: option.value,
                                label: counted ? `${option.label} (${option.count})` : option.label,
                            }),
                        ),
                    ]}
                />
            );
        case 'multi': {
            const chosen = Array.isArray(value) ? value : [];
            const options = optionsFor(rows, column, chosen);
            return <Choices label={column.label} {...{ options, chosen, counted, onChange }} />;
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

function Choices({
    label,
    options,
    chosen,
    counted,
    onChange,
}: {
    label: string;
    options: ReturnType<typeof optionsFor>;
    chosen: string[];
    counted: boolean;
    onChange: (chosen: string[]) => void;
}) {
    const [wanted, setWanted] = useState('');
    const shown = options.filter((option) => option.label.toLowerCase().includes(wanted.trim().toLowerCase()));

    return (
        <Fieldset label={label}>
            {options.length > MANY && (
                <input
                    className="input mb-1"
                    aria-label={`Find in ${label}`}
                    placeholder="Find…"
                    autoComplete="off"
                    value={wanted}
                    onChange={(event) => setWanted(event.target.value)}
                />
            )}
            <div className={cn('-mx-2', options.length > MANY && 'max-h-52 overflow-y-auto overscroll-contain')}>
                {shown.map((option) => (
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
                {shown.length === 0 && (
                    <p className="px-2 py-1 text-fg-muted">{options.length === 0 ? 'No values yet' : 'None match'}</p>
                )}
            </div>
        </Fieldset>
    );
}
