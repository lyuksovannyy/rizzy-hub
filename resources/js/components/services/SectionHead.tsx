import type { ReactNode } from 'react';

import { cn } from '@/lib/utils';

/**
 * What stands above a list on the service and database pages: its name, one sentence, and the button
 * that adds to it, always at the right of the same line whatever the list's length.
 */
export default function SectionHead({
    title,
    titleHidden = false,
    note,
    action,
}: {
    title: string;
    /** The open tab right above says it already; only screen readers still need the heading. */
    titleHidden?: boolean;
    note?: ReactNode;
    action?: ReactNode;
}) {
    return (
        <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-3">
            <div className={cn('min-w-0 flex-1 space-y-1', note && 'basis-64')}>
                <h2 className={cn('text-base font-medium', titleHidden && 'sr-only')}>{title}</h2>
                {note && <p className="max-w-prose text-sm text-fg-muted">{note}</p>}
            </div>
            {action}
        </div>
    );
}
