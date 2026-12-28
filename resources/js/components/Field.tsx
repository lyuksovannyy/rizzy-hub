import { useId, useState } from 'react';
import type { InputHTMLAttributes } from 'react';

import { answersItself, inWords, useFieldError } from '@/lib/fieldErrors';

/** A labelled input. With maxLength it stops at the limit and counts down near it. */
export default function Field({
    label,
    error: given,
    problem,
    ...input
}: InputHTMLAttributes<HTMLInputElement> & {
    label: string;
    error?: string;
    /** What is wrong with the text as it stands. An error goes with the next key, this one stays until it is right. */
    problem?: string | null;
}) {
    const errorId = useId();
    const [refused, changed] = useFieldError(given);
    const error = problem ?? refused;
    const [length, setLength] = useState(String(input.defaultValue ?? input.value ?? '').length);
    const max = input.maxLength;

    return (
        <label className="block">
            <span className="label flex gap-2">
                {label}
                {max !== undefined && length > max * 0.8 && (
                    <span className="ml-auto font-normal tracking-normal normal-case tabular-nums">
                        {length}/{max}
                    </span>
                )}
            </span>
            <input
                className="input"
                aria-invalid={error ? true : undefined}
                aria-describedby={error ? errorId : undefined}
                ref={answersItself}
                {...input}
                onInput={(event) => {
                    changed();
                    setLength(event.currentTarget.value.length);
                    input.onInput?.(event);
                }}
            />
            {error && (
                <p id={errorId} role="alert" className="error">
                    {inWords(error, label, 'Type', input.placeholder)}
                </p>
            )}
        </label>
    );
}
