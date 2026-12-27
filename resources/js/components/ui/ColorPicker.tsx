import { useId } from 'react';

import Icon from '@/components/ui/Icon';
import { colorClass } from '@/lib/entityIcon';
import { useFieldError } from '@/lib/fieldErrors';
import { cn } from '@/lib/utils';
import { entityColors } from '@/types/look';
import type { EntityColor } from '@/types/look';

const names: Record<EntityColor, string> = {
    slate: 'Slate',
    lime: 'Lime',
    green: 'Green',
    teal: 'Teal',
    blue: 'Blue',
    violet: 'Violet',
    pink: 'Pink',
};

/** Picks one of the seven hues, or none. Each is a word in its own colour, as the name will be. */
export default function ColorPicker({
    label = 'Colour',
    name,
    value,
    onChange,
    error: given,
}: {
    label?: string;
    name: string;
    value: EntityColor | null;
    onChange: (color: EntityColor | null) => void;
    error?: string;
}) {
    const id = useId();
    const [error, changed] = useFieldError(given);

    return (
        <fieldset aria-describedby={error ? `${id}-error` : undefined}>
            <legend className="label">{label}</legend>
            <div className="flex flex-wrap gap-1.5">
                {[null, ...entityColors].map((color) => (
                    <label
                        key={color ?? 'none'}
                        className={cn(
                            'flex min-h-8 cursor-pointer items-center gap-1.5 rounded-full px-2.5 text-sm ring-1 ring-line-strong ring-inset',
                            'hover:bg-hover has-checked:bg-surface-2 has-checked:ring-control-edge has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-focus pointer-coarse:min-h-11 pointer-coarse:px-3.5',
                            color ? colorClass[color] : 'text-fg',
                        )}
                    >
                        <input
                            type="radio"
                            name={name}
                            value={color ?? ''}
                            checked={value === color}
                            onChange={() => {
                                changed();
                                onChange(color);
                            }}
                            className="sr-only"
                        />
                        {/* The tick takes the dot's place, so nothing moves. */}
                        <span className="flex size-3.5 items-center justify-center">
                            {value === color ? (
                                <Icon name="check" size={14} />
                            ) : (
                                <span
                                    className={cn(
                                        'size-2.5 rounded-full',
                                        color ? 'bg-current' : 'ring-1 ring-current',
                                    )}
                                />
                            )}
                        </span>
                        {color ? names[color] : 'None'}
                    </label>
                ))}
            </div>
            {error && (
                <p id={`${id}-error`} role="alert" className="error">
                    {error}
                </p>
            )}
        </fieldset>
    );
}
