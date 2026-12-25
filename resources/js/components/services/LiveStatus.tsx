import Status from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import type { Seen } from '@/types/health';

/** What a service or database does: its status, what is wrong, and when that was seen if it is old. */
export default function LiveStatus({ status, seen }: { status: string; seen?: Seen | null }) {
    return (
        <>
            <Status value={status} detail={seen?.detail ?? undefined} />
            {seen?.stale && (
                <span className="text-fg-muted">
                    , last seen <Time value={seen.at} />
                </span>
            )}
        </>
    );
}
