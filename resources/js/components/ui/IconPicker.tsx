import { useId, useRef, useState } from 'react';
import type { KeyboardEvent, ReactNode } from 'react';

import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/base/popover';
import EntityIcon from '@/components/ui/EntityIcon';
import type { IconFallback } from '@/components/ui/EntityIcon';
import Icon, { useBrands } from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import SearchField from '@/components/ui/SearchField';
import { parseIcon } from '@/lib/entityIcon';
import { inWords, useFieldError } from '@/lib/fieldErrors';
import { iconChoices } from '@/lib/iconChoices';
import type { EntityColor } from '@/types/look';

interface Choice {
    value: string;
    label: string;
}

const hubIcons: Choice[] = Object.entries(iconChoices).map(([value, label]) => ({ value, label }));

/** The place an arrow key leads to in a grid of `columns`, or null at its edge. */
export function nextCell(from: number, key: string, count: number, columns: number): number | null {
    const step = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: columns, ArrowUp: -columns }[key];
    const to = key === 'Home' ? 0 : key === 'End' ? count - 1 : step === undefined ? -1 : from + step;
    return to >= 0 && to < count ? to : null;
}

/**
 * Picks an icon: one of the hub's, a product's logo, a link to a picture, and with `files` a picture in the
 * repository or in the container. An empty value stands for `fallback`.
 */
export default function IconPicker({
    label = 'Icon',
    name,
    value,
    onChange,
    fallback,
    color,
    files = false,
    error: given,
}: {
    label?: string;
    name: string;
    value: string;
    onChange: (value: string) => void;
    fallback: IconFallback;
    /** The hub's icons are drawn in it, as they will be. */
    color?: EntityColor | null;
    files?: boolean;
    error?: string;
}) {
    const id = useId();
    const trigger = useRef<HTMLButtonElement>(null);
    const [open, setOpen] = useState(false);
    const [error, changed] = useFieldError(given);
    const brands = useBrands();
    const chosen = value ? parseIcon(value) : null;
    const isFile = chosen?.kind === 'repo' || chosen?.kind === 'container';
    const words = !value
        ? 'Default'
        : chosen?.kind === 'hub'
          ? (iconChoices[chosen.name as IconName] ?? chosen.name)
          : chosen?.kind === 'brand'
            ? (brands?.[chosen.name]?.label ?? chosen.name)
            : value;

    const pick = (next: string) => {
        changed();
        onChange(next);
        setOpen(false);
    };

    return (
        <div>
            <span id={`${id}-label`} className="label">
                {label}
            </span>
            <Popover open={open} onOpenChange={setOpen}>
                <PopoverTrigger
                    ref={trigger}
                    id={id}
                    type="button"
                    aria-labelledby={`${id}-label ${id}`}
                    aria-invalid={error ? true : undefined}
                    aria-describedby={error ? `${id}-error` : undefined}
                    className="input flex cursor-pointer items-center gap-2.5 text-left hover:bg-hover"
                >
                    <EntityIcon icon={value} color={color} fallback={fallback} size={20} />
                    <span className="min-w-0 flex-1 truncate" title={words}>
                        {words}
                    </span>
                    <Icon name="chevron" size={14} className="text-fg-muted" />
                </PopoverTrigger>
                <PopoverContent aria-label={label} className="w-88 space-y-4" finalFocus={trigger}>
                    <Choices value={value} fallback={fallback} color={color} onPick={pick} />
                    <AddressField
                        label="Image link"
                        placeholder="https://example.com/icon.png"
                        initial={chosen?.kind === 'image' ? value : ''}
                        help="Your browser loads it from there each time."
                        wrong="Type the whole address, starting with https://, without a user name or password in it."
                        isRight={(text) => parseIcon(text)?.kind === 'image'}
                        onUse={pick}
                    />
                    {files && (
                        <AddressField
                            label="File"
                            placeholder="repo:assets/icon.png"
                            initial={isFile ? value : ''}
                            help="repo:path in the repository, or container:/path in the container"
                            wrong="Type repo:path or container:/path, without .. in it."
                            isRight={(text) => ['repo', 'container'].includes(parseIcon(text)?.kind ?? '')}
                            onUse={pick}
                        />
                    )}
                </PopoverContent>
            </Popover>
            <input type="hidden" name={name} value={value} />
            {error && (
                <p id={`${id}-error`} role="alert" className="error">
                    {inWords(error, label, 'Choose')}
                </p>
            )}
        </div>
    );
}

function Choices({
    value,
    fallback,
    color,
    onPick,
}: {
    value: string;
    fallback: IconFallback;
    color?: EntityColor | null;
    onPick: (value: string) => void;
}) {
    const [typed, setTyped] = useState('');
    const known = useBrands();
    const lists = useRef<HTMLDivElement>(null);
    const text = typed.trim().toLowerCase();
    const matching = (choices: Choice[]) =>
        choices.filter(({ value, label }) => `${label} ${value}`.toLowerCase().includes(text));
    const icons = matching([{ value: '', label: 'Default' }, ...hubIcons]);
    const brands = matching(
        Object.entries(known ?? {})
            .map(([brand, { label }]) => ({ value: `brand:${brand}`, label }))
            .sort((a, b) => a.label.localeCompare(b.label)),
    );
    const first = icons[0] ?? brands[0];
    const draw = (title: string, choices: Choice[]) =>
        choices.length > 0 && (
            <Grid title={title} choices={choices} value={value} fallback={fallback} color={color} onPick={onPick} />
        );

    return (
        <div className="space-y-3">
            <SearchField
                label="Search the icons"
                placeholder="Search icons and brands"
                value={typed}
                onChange={setTyped}
                onKeyDown={(event) => {
                    if (event.key === 'ArrowDown') {
                        event.preventDefault();
                        lists.current?.querySelector<HTMLElement>('button[tabindex="0"]')?.focus();
                    } else if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
                        event.preventDefault();
                        if (text && first) onPick(first.value);
                    }
                }}
            />
            <div ref={lists} className="-mx-1 h-56 space-y-3 overflow-y-auto overscroll-contain px-1 py-0.5">
                {draw('Icons', icons)}
                {draw('Brands', brands)}
                {!first && <p className="text-fg-muted">No icon has that name. An image link works too.</p>}
            </div>
            <p role="status" className="sr-only">
                {text && `${icons.length + brands.length} found`}
            </p>
        </div>
    );
}

/** One tab stop; the arrow keys walk through it. */
function Grid({
    title,
    choices,
    value,
    fallback,
    color,
    onPick,
}: {
    title: string;
    choices: Choice[];
    value: string;
    fallback: IconFallback;
    color?: EntityColor | null;
    onPick: (value: string) => void;
}) {
    const id = useId();
    const grid = useRef<HTMLDivElement>(null);
    const [at, setAt] = useState<string | null>(null);
    const has = (wanted: string | null) => choices.some((choice) => choice.value === wanted);
    const stop = has(at) ? at : has(value) ? value : choices[0].value;

    const walk = (event: KeyboardEvent, from: number) => {
        const columns = getComputedStyle(grid.current!).gridTemplateColumns.split(' ').length;
        const to = nextCell(from, event.key, choices.length, columns);
        if (to === null) return;
        event.preventDefault();
        setAt(choices[to].value);
        grid.current!.querySelectorAll('button')[to].focus();
    };

    return (
        <div role="group" aria-labelledby={id}>
            <h3 id={id} className="mb-1.5 text-xs text-fg-muted">
                {title}
            </h3>
            <div
                ref={grid}
                className="grid grid-cols-[repeat(auto-fill,minmax(2.25rem,1fr))] gap-1 pointer-coarse:grid-cols-[repeat(auto-fill,minmax(2.75rem,1fr))]"
            >
                {choices.map((choice, index) => (
                    <button
                        key={choice.value}
                        type="button"
                        tabIndex={choice.value === stop ? 0 : -1}
                        aria-label={choice.label}
                        aria-pressed={choice.value === value}
                        title={choice.label}
                        onClick={() => onPick(choice.value)}
                        onFocus={() => setAt(choice.value)}
                        onKeyDown={(event) => walk(event, index)}
                        className="flex h-9 items-center justify-center rounded-lg ring-inset hover:bg-hover aria-pressed:bg-surface-2 aria-pressed:ring-1 aria-pressed:ring-control-edge pointer-coarse:h-11"
                    >
                        <EntityIcon icon={choice.value} color={color} fallback={fallback} size={20} />
                    </button>
                ))}
            </div>
        </div>
    );
}

/** An address that is used once it is whole: half of one would be asked for at every key. */
function AddressField({
    label,
    placeholder,
    initial,
    help,
    wrong,
    isRight,
    onUse,
}: {
    label: string;
    placeholder: string;
    initial: string;
    help: ReactNode;
    /** What to type instead. */
    wrong: string;
    isRight: (text: string) => boolean;
    onUse: (text: string) => void;
}) {
    const id = useId();
    const [typed, setTyped] = useState(initial);
    const [refused, setRefused] = useState(false);
    const use = () => (isRight(typed.trim()) ? onUse(typed.trim()) : setRefused(true));

    return (
        <div>
            <label htmlFor={id} className="label">
                {label}
            </label>
            <div className="flex gap-2">
                <input
                    id={id}
                    className="input min-w-0 font-mono"
                    inputMode="url"
                    autoComplete="off"
                    spellCheck={false}
                    placeholder={placeholder}
                    value={typed}
                    maxLength={2000}
                    aria-invalid={refused || undefined}
                    aria-describedby={`${id}-help`}
                    onChange={(event) => {
                        setTyped(event.target.value);
                        setRefused(false);
                    }}
                    onKeyDown={(event) => {
                        if (event.key !== 'Enter' || event.nativeEvent.isComposing) return;
                        event.preventDefault();
                        use();
                    }}
                />
                <button type="button" className="btn-ghost shrink-0" onClick={use}>
                    Use
                    <span className="sr-only"> this {label.toLowerCase()}</span>
                </button>
            </div>
            <p
                id={`${id}-help`}
                role={refused ? 'alert' : undefined}
                className={refused ? 'error' : 'mt-1.5 text-xs text-fg-muted'}
            >
                {refused ? wrong : help}
            </p>
        </div>
    );
}
