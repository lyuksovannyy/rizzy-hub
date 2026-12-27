import { useId, useRef } from 'react';
import type { ComponentProps, ReactNode, Ref } from 'react';

import Icon from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

type Input = Omit<ComponentProps<'input'>, 'value' | 'onChange' | 'size' | 'type' | 'className' | 'ref' | 'id'>;

/**
 * Every search in the panel: the magnifier, the words, and a button that clears them. Escape clears
 * them too, and only then closes what is around the field. A field whose value is sent with a form is
 * an `.input`, even when it suggests.
 */
export default function SearchField({
    value,
    onChange,
    label,
    showLabel = false,
    placeholder,
    size = 'default',
    plain = false,
    trailing,
    className,
    ref,
    onKeyDown,
    ...input
}: Input & {
    value: string;
    onChange: (value: string) => void;
    /** What it searches, for screen readers; `showLabel` puts it above the field. */
    label: string;
    showLabel?: boolean;
    placeholder?: string;
    /** `large` fills the height of the box it is in. */
    size?: 'default' | 'large';
    /** Without an edge or a fill of its own. */
    plain?: boolean;
    /** Stands at the end of the field. */
    trailing?: ReactNode;
    className?: string;
    ref?: Ref<HTMLInputElement>;
}) {
    const id = useId();
    const field = useRef<HTMLInputElement | null>(null);

    const box = (
        // A label, so a press on the magnifier lands in the field.
        <label
            htmlFor={id}
            data-size={size}
            data-plain={plain || undefined}
            className={cn('search', !showLabel && className)}
        >
            <Icon name="search" className="shrink-0 text-fg-subtle" />
            <input
                autoComplete="off"
                spellCheck={false}
                enterKeyHint="search"
                {...input}
                id={id}
                ref={(element) => {
                    field.current = element;
                    if (typeof ref === 'function') return ref(element);
                    if (ref) ref.current = element;
                }}
                // A dialog doesn't ask whether to discard what was typed into a search.
                type="search"
                aria-label={label}
                placeholder={placeholder}
                value={value}
                onChange={(event) => onChange(event.target.value)}
                onKeyDown={(event) => {
                    onKeyDown?.(event);
                    if (event.key !== 'Escape' || event.isPropagationStopped() || value === '') return;
                    event.preventDefault();
                    event.stopPropagation();
                    onChange('');
                }}
            />
            {value !== '' && !input.disabled && (
                <button
                    type="button"
                    aria-label="Clear the search"
                    onClick={() => {
                        onChange('');
                        field.current?.focus();
                    }}
                    className="tap -mr-1.5 shrink-0 justify-center rounded-full p-1.5 text-fg-muted hover:bg-hover hover:text-fg"
                >
                    <Icon name="close" size={14} />
                </button>
            )}
            {trailing}
        </label>
    );
    if (!showLabel) return box;

    return (
        <div className={className}>
            <label htmlFor={id} className="label">
                {label}
            </label>
            {box}
        </div>
    );
}
