import type { ReactNode } from 'react';

import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';

export default function EmptyState({ icon, title, children }: { icon: IconName; title: string; children?: ReactNode }) {
    return (
        <div className="flex animate-enter flex-col items-center gap-2 rounded-xl bg-surface px-6 py-12 ring-1 ring-line ring-inset text-center">
            <Icon name={icon} size={28} className="text-fg-subtle" />
            <p className="text-base/7 font-medium">{title}</p>
            {children && <div className="max-w-sm text-sm/6 text-fg-muted">{children}</div>}
        </div>
    );
}
