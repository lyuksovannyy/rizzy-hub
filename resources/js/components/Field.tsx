import type { InputHTMLAttributes } from 'react';

export default function Field({
    label,
    error,
    ...input
}: InputHTMLAttributes<HTMLInputElement> & { label: string; error?: string }) {
    return (
        <label className="block">
            <span className="label">{label}</span>
            <input className="input" {...input} />
            {error && <p className="error">{error}</p>}
        </label>
    );
}
