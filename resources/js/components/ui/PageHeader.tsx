import type { ReactNode } from 'react';

import EntityIcon from '@/components/ui/EntityIcon';
import type { IconFallback } from '@/components/ui/EntityIcon';
import { colorClass } from '@/lib/entityIcon';
import { cn } from '@/lib/utils';
import type { Look } from '@/types/look';

/**
 * The one page heading every page uses: icon or status, title, a line of details, and actions
 * that wrap under the title on narrow screens. The way back is the top bar's breadcrumb.
 */
/** As big as the tile the icon used to sit on (size-11). */
export const PAGE_ICON_SIZE = 44;

export default function PageHeader({
    icon,
    look,
    status,
    title,
    description,
    actions,
}: {
    icon?: IconFallback;
    /** What a person chose for the project, service or server the page is about; `icon` then stands in for a missing one. */
    look?: Look;
    /** Shown before the title instead of an icon, e.g. a `Status` or a logo. */
    status?: ReactNode;
    title: string;
    description?: ReactNode;
    actions?: ReactNode;
}) {
    return (
        <header className="space-y-2">
            <div className="flex flex-wrap items-start gap-x-4 gap-y-3">
                <div className="min-w-0 flex-1 basis-64 space-y-1">
                    <div className="flex items-center gap-3">
                        {icon && (
                            <EntityIcon
                                icon={look?.icon}
                                color={look?.color}
                                fallback={icon}
                                size={PAGE_ICON_SIZE}
                                className="page-icon"
                            />
                        )}
                        {status}
                        <h1
                            className={cn(
                                'min-w-0 text-2xl font-semibold tracking-tight wrap-anywhere',
                                look?.color && colorClass[look.color],
                            )}
                        >
                            {title}
                        </h1>
                    </div>
                    {description && <div className="max-w-3xl text-sm text-fg-muted">{description}</div>}
                </div>
                {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
            </div>
        </header>
    );
}
