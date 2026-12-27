import { opposite, timeIn, useNow } from '@/lib/time';
import type { TimeForm } from '@/lib/time';

/** A timestamp in one form, and in the opposite one on hover: "3 hours ago" and "27 Dec 2026, 15:30". */
export default function Time({
    value,
    form = 'relative',
    className,
}: {
    value: string | null | undefined;
    form?: TimeForm;
    className?: string;
}) {
    useNow();
    if (!value) {
        return null;
    }

    return (
        <time dateTime={value} title={timeIn(value, opposite(form))} className={className}>
            {timeIn(value, form)}
        </time>
    );
}
