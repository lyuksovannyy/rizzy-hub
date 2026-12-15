import type { KeyboardEvent, ReactNode } from 'react';

/**
 * A row of mutually exclusive choices, like a radio group that looks like buttons. One stop in
 * the tab order; arrow keys move and select, as the ARIA radio group pattern expects.
 */
export default function Segmented<T extends string>({
    label,
    value,
    options,
    onChange,
}: {
    label: string;
    value: T;
    options: { value: T; label: ReactNode }[];
    onChange: (value: T) => void;
}) {
    const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
        const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
        if (!step) return;
        event.preventDefault();
        const index = options.findIndex((option) => option.value === value);
        const next = options[(index + step + options.length) % options.length];
        onChange(next.value);
        event.currentTarget.querySelector<HTMLElement>(`[data-value="${CSS.escape(next.value)}"]`)?.focus();
    };

    return (
        <div
            role="radiogroup"
            aria-label={label}
            onKeyDown={onKeyDown}
            className="inline-flex flex-wrap gap-1 rounded-[calc(var(--radius-md)+0.25rem)] bg-surface-2 p-1"
        >
            {options.map((option) => {
                const checked = value === option.value;
                return (
                    <button
                        key={option.value}
                        type="button"
                        role="radio"
                        aria-checked={checked}
                        tabIndex={checked ? 0 : -1}
                        data-value={option.value}
                        onClick={() => onChange(option.value)}
                        className={`inline-flex items-center gap-2 rounded-md border border-transparent px-3 py-1.5 text-sm ${
                            checked
                                ? 'bg-surface font-medium text-fg shadow-[var(--shadow-raised)]'
                                : 'text-fg-muted hover:bg-surface/50 hover:text-fg'
                        }`}
                    >
                        {option.label}
                    </button>
                );
            })}
        </div>
    );
}
