import type { ReactNode } from 'react';

/** A row of mutually exclusive choices, like a radio group that looks like buttons. */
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
    return (
        <div role="radiogroup" aria-label={label} className="inline-flex flex-wrap gap-1 rounded-lg bg-surface-2 p-1">
            {options.map((option) => (
                <button
                    key={option.value}
                    type="button"
                    role="radio"
                    aria-checked={value === option.value}
                    onClick={() => onChange(option.value)}
                    className={`inline-flex items-center gap-2 rounded-md px-3 py-1.5 text-sm ${
                        value === option.value ? 'bg-surface text-fg shadow-sm' : 'text-fg-muted hover:text-fg'
                    }`}
                >
                    {option.label}
                </button>
            ))}
        </div>
    );
}
