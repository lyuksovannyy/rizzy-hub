import type { ReactNode } from 'react';

/** The heading of a section inside a page, a sentence about it and what can be done there. The section spaces its content. */
export default function SectionHeader({
    id,
    title,
    description,
    actions,
}: {
    /** For the section's `aria-labelledby`. */
    id?: string;
    title: string;
    description?: ReactNode;
    actions?: ReactNode;
}) {
    return (
        <div className="flex flex-wrap items-center gap-x-4 gap-y-3">
            <div className="min-w-0 flex-1 basis-64 space-y-1">
                <h2 id={id} className="text-base font-medium">
                    {title}
                </h2>
                {description && <div className="max-w-prose text-sm text-fg-muted">{description}</div>}
            </div>
            {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
        </div>
    );
}
