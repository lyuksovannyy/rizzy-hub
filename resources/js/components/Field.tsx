import { useId, useState } from 'react';
import type { InputHTMLAttributes } from 'react';

/** A labelled input. With maxLength it stops at the limit and counts down near it. */
export default function Field({
    label,
    error,
    ...input
}: InputHTMLAttributes<HTMLInputElement> & { label: string; error?: string }) {
    const errorId = useId();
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
                {...input}
                onInput={(event) => {
                    setLength(event.currentTarget.value.length);
                    input.onInput?.(event);
                }}
            />
            {error && (
                <p id={errorId} role="alert" className="error">
                    {error}
                </p>
            )}
        </label>
    );
}
