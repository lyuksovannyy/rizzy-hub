import { useId } from 'react';
import type { ReactNode, SelectHTMLAttributes } from 'react';

import { answersItself, inWords, useFieldError } from '@/lib/fieldErrors';

export interface SelectOption {
    value: string;
    label: string;
    disabled?: boolean;
}

/** A labelled dropdown; the select's twin of `Field`. */
export default function SelectField({
    label,
    options,
    hint,
    error: given,
    ...select
}: Omit<SelectHTMLAttributes<HTMLSelectElement>, 'children' | 'className'> & {
    label: string;
    options: SelectOption[];
    /** One line of help under the control. */
    hint?: ReactNode;
    error?: string;
}) {
    const id = useId();
    const [error, changed] = useFieldError(given);
    const described = [error && `${id}-error`, hint && `${id}-hint`].filter(Boolean).join(' ');

    return (
        <div>
            <label htmlFor={select.id ?? id} className="label">
                {label}
            </label>
            <select
                id={id}
                className="input"
                aria-invalid={error ? true : undefined}
                aria-describedby={described || undefined}
                ref={answersItself}
                {...select}
                onChange={(event) => {
                    changed();
                    select.onChange?.(event);
                }}
            >
                {options.map((option) => (
                    <option key={option.value} value={option.value} disabled={option.disabled}>
                        {option.label}
                    </option>
                ))}
            </select>
            {error && (
                <p id={`${id}-error`} role="alert" className="error">
                    {inWords(error, label, 'Choose')}
                </p>
            )}
            {hint && (
                <p id={`${id}-hint`} className="mt-1.5 text-xs text-fg-muted">
                    {hint}
                </p>
            )}
        </div>
    );
}
