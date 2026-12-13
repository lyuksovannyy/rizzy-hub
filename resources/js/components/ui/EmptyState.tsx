import type { ReactNode } from 'react';

import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';

export default function EmptyState({ icon, title, children }: { icon: IconName; title: string; children?: ReactNode }) {
    return (
        <div className="flex animate-enter flex-col items-center gap-2 rounded-xl border border-dashed border-line-strong px-6 py-12 text-center">
            <Icon name={icon} size={28} className="text-fg-subtle" />
            <p className="font-medium">{title}</p>
            {children && <div className="max-w-sm text-sm text-fg-muted">{children}</div>}
        </div>
    );
}
