import type { ReactNode } from 'react';

import Icon from '@/components/ui/Icon';
import Time from '@/components/ui/Time';
import { turn } from '@/components/ui/turn';
import type { Group } from '@/lib/list';
import { isDay } from '@/lib/time';
import { cn } from '@/lib/utils';

/** A group's name and total, and the button that folds it. */
export default function GroupHeader({
    group,
    continued,
    title,
    detail,
    onFold,
}: {
    group: Group;
    continued: boolean;
    title?: ReactNode;
    detail?: ReactNode;
    onFold: (key: string, folded: boolean) => void;
}) {
    return (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <button
                type="button"
                aria-expanded={!group.collapsed}
                disabled={group.count === 0}
                onClick={() => onFold(group.key, !group.collapsed)}
                className="tap -ml-1.5 min-w-0 gap-2 px-1.5 py-1 text-left text-sm font-medium text-fg not-off:hover:bg-hover"
            >
                <Icon
                    name="chevron"
                    size={14}
                    className={cn(
                        'text-fg-muted',
                        turn,
                        group.collapsed && '-rotate-90',
                        group.count === 0 && 'invisible',
                    )}
                />
                <span className="min-w-0 wrap-anywhere">
                    {title ?? (isDay(group.key) ? <Time value={group.key} form="day" /> : group.label)}
                </span>
                <span className="rounded-full bg-surface-2 px-2 text-xs/5 font-medium text-fg-muted tabular-nums">
                    {group.count}
                </span>
                {continued && <span className="text-xs font-normal text-fg-muted">continued</span>}
            </button>
            {detail && <div className="tap-links ml-auto min-w-0 text-xs font-normal text-fg-muted">{detail}</div>}
        </div>
    );
}
