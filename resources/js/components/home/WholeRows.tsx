import { Link } from '@inertiajs/react';
import { useLayoutEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import { CountOf } from '@/components/ui/StatusCounts';
import { rowsToShow } from '@/lib/fit';
import { unlockFirst, useUnlocked } from '@/lib/unlock';
import { cn } from '@/lib/utils';
import { summarise } from '@/lib/workload';
import type { StatusCount } from '@/lib/workload';

/** The line that says how many are left out. */
const MORE = 32;

const asOne = (counts: StatusCount[]) =>
    counts.flatMap(({ count }) => Array.from({ length: count }, () => ({ status: 'needs-attention' })));

/**
 * A widget's rows, as many as fit whole, then a line that links to the rest. Mark each with
 * `data-whole-row`. A row in trouble is never left out while a healthy one is shown; the line says how
 * many there was no room for. A widget as tall as its content, as on a phone, shows them all.
 */
export default function WholeRows({
    href,
    troubles,
    className,
    moreClassName,
    children,
}: {
    /** The page with the full list. */
    href: string;
    /** For each row the status that asks for a look, or null for one that is fine. */
    troubles: (string | null)[];
    className?: string;
    moreClassName?: string;
    children: ReactNode;
}) {
    const box = useRef<HTMLDivElement>(null);
    const [hidden, setHidden] = useState<number[]>([]);
    const locked = !useUnlocked();

    useLayoutEffect(() => {
        const element = box.current;
        if (!element) return;
        const fit = () => {
            const rows = [...element.querySelectorAll<HTMLElement>('[data-whole-row]')];
            rows.forEach((row) => (row.hidden = false));
            const { top } = element.getBoundingClientRect();
            const boxes = rows.map((row) => row.getBoundingClientRect());
            const above = (boxes[0]?.top ?? top) - top;
            const shown = rowsToShow(
                boxes.map(({ height }) => height),
                troubles.map((status) => status !== null),
                { room: element.clientHeight + 1 - above, more: MORE },
            );
            rows.forEach((row, index) => (row.hidden = !shown[index]));
            setHidden([...shown.keys()].filter((index) => !shown[index]));
        };
        fit();
        const observer = new ResizeObserver(fit);
        observer.observe(element);
        return () => observer.disconnect();
        // `troubles` comes with the rows.
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [children]);
    const missed = summarise(hidden.flatMap((index) => (troubles[index] ? [{ status: troubles[index] }] : [])));
    // One count always fits on the line; what is behind it is told on hover, and by the page it leads to.
    const told = missed.length > 1 ? summarise(asOne(missed)) : missed;

    return (
        <div ref={box} className={cn('min-h-0 flex-1 overflow-hidden', className)}>
            {children}
            {hidden.length > 0 && (
                // The box ends right under it, so a finger's target reaches up.
                <div className="tap-links [--tap-down:0px] [--tap-up:-0.75rem]">
                    <Link
                        href={href}
                        title={missed.map(({ count, label }) => `${count} ${label}`).join(', ') || undefined}
                        onClick={(event) => unlockFirst(event, locked)}
                        className={cn(
                            'flex h-8 items-center text-xs text-fg-muted hover:text-fg hover:underline',
                            moreClassName,
                        )}
                    >
                        <span className="flex min-w-0 gap-x-3 overflow-hidden">
                            <span className="shrink-0">{hidden.length} more</span>
                            {told.map((count) => (
                                <CountOf key={count.status} {...count} />
                            ))}
                        </span>
                    </Link>
                </div>
            )}
        </div>
    );
}
