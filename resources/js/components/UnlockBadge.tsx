import { Link, usePage } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import type { SharedProps } from '@/types';

function remaining(until: number): string {
    const seconds = Math.max(0, until - Math.floor(Date.now() / 1000));
    const minutes = Math.ceil(seconds / 60);

    return minutes >= 60 ? `${Math.floor(minutes / 60)}h ${minutes % 60}m` : `${minutes}m`;
}

/** Always visible: shows whether full access is unlocked, and locks it in one click. */
export default function UnlockBadge() {
    const { unlockedUntil } = usePage<SharedProps>().props;
    const [, tick] = useState(0);

    useEffect(() => {
        const timer = window.setInterval(() => tick((n) => n + 1), 30_000);
        return () => window.clearInterval(timer);
    }, []);

    if (!unlockedUntil) {
        return (
            <Link href="/unlock" className="btn-ghost" title="Unlock full access">
                <span aria-hidden>🔒</span> Locked
            </Link>
        );
    }

    return (
        <div className="flex items-center gap-2">
            <span
                className="rounded-full border border-amber-700 bg-amber-950/60 px-3 py-1 text-xs font-medium text-amber-200"
                title="Full access ends after an hour without activity"
            >
                Unlocked · {remaining(unlockedUntil)} idle left
            </span>
            <Link href="/unlock" method="delete" as="button" className="btn-ghost">
                Lock now
            </Link>
        </div>
    );
}
