import type { ReactNode } from 'react';

import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';

export default function PageHeader({
    icon,
    title,
    description,
    actions,
}: {
    icon?: IconName;
    title: string;
    description?: ReactNode;
    actions?: ReactNode;
}) {
    return (
        <header className="flex flex-wrap items-start gap-4 border-b border-line pb-5">
            <div className="min-w-0 space-y-1">
                <h1 className="flex items-center gap-2 text-xl font-semibold tracking-tight">
                    {icon && <Icon name={icon} size={20} className="text-fg-muted" />}
                    {title}
                </h1>
                {description && <p className="text-sm text-fg-muted">{description}</p>}
            </div>
            {actions && <div className="ml-auto flex items-center gap-2">{actions}</div>}
        </header>
    );
}
