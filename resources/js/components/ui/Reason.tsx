import type { ReactNode } from 'react';

import Icon from '@/components/ui/Icon';

/**
 * The visible "why" beside a disabled control. Touch screens can't hover a title,
 * so anything that disables a button for longer than a click shows its reason here.
 */
export default function Reason({ id, children }: { id?: string; children?: ReactNode }) {
    if (!children) {
        return null;
    }

    return (
        <p id={id} role="status" className="flex items-start gap-1.5 text-xs text-fg-muted">
            <Icon name="info" size={14} className="mt-px" />
            <span>{children}</span>
        </p>
    );
}
