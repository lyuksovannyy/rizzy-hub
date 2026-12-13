import { formatTime, timeAgo } from '@/lib/time';

/** A timestamp as people read it ("3 hours ago"), with the exact time on hover. */
export default function Time({ value, className }: { value: string | null | undefined; className?: string }) {
    if (!value) {
        return null;
    }

    return (
        <time dateTime={value} title={formatTime(value)} className={className}>
            {timeAgo(value)}
        </time>
    );
}
