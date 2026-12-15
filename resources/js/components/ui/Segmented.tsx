import type { ReactNode } from 'react';

import { ToggleGroup, ToggleGroupItem } from '@/components/ui/base/toggle-group';

/** A row of mutually exclusive choices; one tab stop, arrow keys move between them. */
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
        <ToggleGroup
            aria-label={label}
            value={[value]}
            // A pressed option stays pressed: clicking it again would otherwise leave nothing chosen.
            onValueChange={(next) => next[0] && onChange(next[0] as T)}
        >
            {options.map((option) => (
                <ToggleGroupItem key={option.value} value={option.value}>
                    {option.label}
                </ToggleGroupItem>
            ))}
        </ToggleGroup>
    );
}
