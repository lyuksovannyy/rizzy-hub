import type { ReactNode } from 'react';

import { cn } from '@/lib/utils';

/** The heading of a section inside a page, a sentence about it and what can be done there. The section spaces its content. */
export default function SectionHeader({
    id,
    title,
    titleHidden = false,
    description,
    actions,
}: {
    /** For the section's `aria-labelledby`. */
    id?: string;
    title: string;
    /** The open tab right above says it already; only screen readers still need the heading. */
    titleHidden?: boolean;
    description?: ReactNode;
    actions?: ReactNode;
}) {
    return (
        <div className="flex flex-wrap items-center gap-x-4 gap-y-3">
            <div className={cn('min-w-0 flex-1 space-y-1', description ? 'basis-64' : 'basis-32')}>
                <h2 id={id} className={cn('text-base font-medium', titleHidden && 'sr-only')}>
                    {title}
                </h2>
                {description && <div className="max-w-prose text-sm text-fg-muted">{description}</div>}
            </div>
            {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
        </div>
    );
}
