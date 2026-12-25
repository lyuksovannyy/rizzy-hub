import Time from '@/components/ui/Time';
import type { Seen } from '@/types/health';

/** Goes right after a service's status word: what is wrong, and when that was seen if it is old. */
export default function SeenNote({ seen }: { seen: Seen | null | undefined }) {
    return (
        <>
            {seen?.detail && `: ${seen.detail}`}
            {seen?.stale && (
                <>
                    , last seen <Time value={seen.at} />
                </>
            )}
        </>
    );
}
