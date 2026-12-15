import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';

/**
 * The one page heading every page uses: optional back link, icon or status, title, a line of
 * details, and actions that wrap under the title on narrow screens.
 */
export default function PageHeader({
    icon,
    status,
    title,
    back,
    description,
    actions,
}: {
    icon?: IconName;
    /** Shown before the title instead of an icon, e.g. a StatusDot or badge. */
    status?: ReactNode;
    title: string;
    back?: { href: string; label: string };
    description?: ReactNode;
    actions?: ReactNode;
}) {
    return (
        <header className="space-y-2">
            {back && (
                <Link
                    href={back.href}
                    className="tap -ml-1 inline-flex max-w-full gap-1 px-1 text-sm text-fg-muted hover:text-fg"
                >
                    <Icon name="back" size={14} className="self-center" />
                    <span className="truncate" title={back.label}>
                        {back.label}
                    </span>
                </Link>
            )}
            <div className="flex flex-wrap items-start gap-x-4 gap-y-3">
                <div className="min-w-0 flex-1 basis-64 space-y-1">
                    <div className="flex items-center gap-3">
                        {icon && (
                            <span className="flex size-11 shrink-0 items-center justify-center rounded-xl border border-line-strong bg-surface shadow-inner">
                                <Icon name={icon} size={20} />
                            </span>
                        )}
                        {status}
                        <h1 className="min-w-0 text-2xl font-semibold tracking-tight">{title}</h1>
                    </div>
                    {description && <div className="max-w-prose text-sm text-fg-muted">{description}</div>}
                </div>
                {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
            </div>
        </header>
    );
}
