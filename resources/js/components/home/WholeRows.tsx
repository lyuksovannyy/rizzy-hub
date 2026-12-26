import { Link } from '@inertiajs/react';
import { useLayoutEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import { unlockFirst, useUnlocked } from '@/lib/unlock';
import { cn } from '@/lib/utils';

/** The line that says how many are left out. */
const MORE = 32;

/**
 * A widget's rows, as many as fit whole, then a line that links to the rest. Mark each with
 * `data-whole-row`. A widget as tall as its content, as on a phone, shows them all.
 */
export default function WholeRows({
    href,
    className,
    moreClassName,
    children,
}: {
    /** The page with the full list. */
    href: string;
    className?: string;
    moreClassName?: string;
    children: ReactNode;
}) {
    const box = useRef<HTMLDivElement>(null);
    const [left, setLeft] = useState(0);
    const locked = !useUnlocked();

    useLayoutEffect(() => {
        const element = box.current;
        if (!element) return;
        const fit = () => {
            const rows = [...element.querySelectorAll<HTMLElement>('[data-whole-row]')];
            rows.forEach((row) => (row.hidden = false));
            const { top } = element.getBoundingClientRect();
            const room = element.clientHeight + 1;
            const ends = rows.map((row) => row.getBoundingClientRect().bottom - top);
            const whole = (ends.at(-1) ?? 0) <= room ? rows.length : ends.filter((end) => end <= room - MORE).length;
            rows.forEach((row, index) => (row.hidden = index >= whole));
            setLeft(rows.length - whole);
        };
        fit();
        const observer = new ResizeObserver(fit);
        observer.observe(element);
        return () => observer.disconnect();
    }, [children]);

    return (
        <div ref={box} className={cn('min-h-0 flex-1 overflow-hidden', className)}>
            {children}
            {left > 0 && (
                <Link
                    href={href}
                    onClick={(event) => unlockFirst(event, locked)}
                    className={cn(
                        'flex h-8 items-center text-xs text-fg-muted hover:text-fg hover:underline',
                        moreClassName,
                    )}
                >
                    {left} more
                </Link>
            )}
        </div>
    );
}
