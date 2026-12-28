import { useState } from 'react';
import type { MouseEvent } from 'react';

import { opposite, timeIn, useNow } from '@/lib/time';
import type { TimeForm } from '@/lib/time';
import { cn } from '@/lib/utils';

/** These answer a tap themselves. A link out of the tab order only repeats the one its card has. */
const WITH_AN_ANSWER = 'button, a:not([tabindex="-1"])';

/**
 * A timestamp in one form, and in the opposite one on hover: "3 hours ago" and "27 Dec 2026, 15:30".
 * Screen readers hear both, and on touch, where nothing hovers, a tap changes one for the other.
 */
export default function Time({
    value,
    form = 'relative',
    className,
}: {
    /** A timestamp, or a day like `2026-12-24`. */
    value: string | null | undefined;
    form?: TimeForm;
    className?: string;
}) {
    useNow();
    const [swapped, setSwapped] = useState(false);
    if (!value) {
        return null;
    }

    const press = (event: MouseEvent<HTMLElement>) => {
        if (event.currentTarget.closest(WITH_AN_ANSWER)) return;
        if (matchMedia('(pointer: coarse)').matches) {
            event.preventDefault();
            setSwapped(!swapped);
            return;
        }
        // It lies above a card's stretched link, or hovering would never reach it, so it hands the click on.
        event.currentTarget
            .closest('.card-interactive')
            ?.querySelector('[data-stretched]')
            ?.dispatchEvent(new window.MouseEvent('click', event.nativeEvent));
    };
    const other = opposite(form);
    const hidden = timeIn(value, swapped ? form : other);

    return (
        <time
            dateTime={value}
            title={hidden}
            onClick={press}
            className={cn(
                'relative z-1 pointer-coarse:after:absolute pointer-coarse:after:-inset-x-1.5 pointer-coarse:after:top-0 pointer-coarse:after:-bottom-2',
                className,
            )}
        >
            {timeIn(value, swapped ? other : form)}
            <span className="sr-only select-none"> ({hidden})</span>
        </time>
    );
}
