import { Link } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import Icon from '@/components/ui/Icon';
import { requestUnlock, useUnlockDeadline } from '@/lib/unlock';

function remaining(deadline: number): string {
    const seconds = Math.max(0, (deadline - Date.now()) / 1000);
    const minutes = Math.ceil(seconds / 60);

    return minutes > 60 ? `${Math.floor(minutes / 60)}h ${minutes % 60}m` : `${minutes}m`;
}

/** Always visible: shows whether full access is unlocked, and locks it in one click. */
export default function UnlockBadge() {
    const deadline = useUnlockDeadline();
    const [, tick] = useState(0);

    useEffect(() => {
        const timer = window.setInterval(() => tick((n) => n + 1), 30_000);
        return () => window.clearInterval(timer);
    }, []);

    if (deadline === null) {
        return (
            <button
                type="button"
                className="btn-ghost max-[22rem]:px-2"
                title="Unlock full access"
                aria-haspopup="dialog"
                onClick={(event) => requestUnlock(undefined, event.currentTarget)}
            >
                <Icon name="lock" /> <span className="max-sm:sr-only">Locked</span>
            </button>
        );
    }

    return (
        <div className="flex items-center gap-2">
            {/* On a phone the time is the lock button itself, so the breadcrumb beside it has room. */}
            <Link
                href="/unlock"
                method="delete"
                as="button"
                className="tap gap-1 justify-center rounded-full border border-privilege/50 bg-privilege/10 px-2 text-xs font-medium whitespace-nowrap text-privilege-ink tabular sm:hidden"
                aria-label={`Lock now, ${remaining(deadline)} of full access left`}
            >
                <Icon name="unlock" size={14} />
                <span className="max-[22rem]:hidden">{remaining(deadline)}</span>
            </Link>
            <span
                className="inline-flex items-center gap-1.5 rounded-full border whitespace-nowrap border-privilege/50 bg-privilege/10 px-3 py-1 text-xs font-medium text-privilege-ink tabular max-sm:hidden"
                title="Full access ends after an hour without activity"
            >
                <Icon name="unlock" size={12} />
                Unlocked · {remaining(deadline)}
                <span className="max-xl:hidden">idle left</span>
            </span>
            <Link href="/unlock" method="delete" as="button" className="btn-ghost max-sm:hidden">
                Lock now
            </Link>
        </div>
    );
}
