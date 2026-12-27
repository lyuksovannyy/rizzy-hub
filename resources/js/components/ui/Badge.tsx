import type { CSSProperties, ReactNode } from 'react';

import { Badge as BaseBadge } from '@/components/ui/base/badge';
import Icon from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

export type Tone = 'neutral' | 'accent' | 'success' | 'warning' | 'danger' | 'info';

export default function Badge({ tone = 'neutral', children }: { tone?: Tone; children: ReactNode }) {
    return <BaseBadge tone={tone}>{children}</BaseBadge>;
}

/**
 * A stable colour per tag name, so "infra" looks the same on every card without storing a colour.
 * Hues run from green round to pink and skip red, orange and amber, which mean danger and warning.
 */
function hue(name: string): number {
    let hash = 0;
    for (const char of name.toLowerCase()) {
        hash = (hash * 31 + char.charCodeAt(0)) % 360;
    }
    return 75 + (hash % 260);
}

export function TagBadge({
    name,
    onClick,
    active,
    onRemove,
}: {
    name: string;
    onClick?: () => void;
    active?: boolean;
    /** Shows a button that takes the tag away. */
    onRemove?: () => void;
}) {
    // The text lightness comes from the theme (--tag-ink-l) so every hue stays above 4.5:1.
    const style = {
        '--tag': `hsl(${hue(name)} 65% 55%)`,
        '--tag-ink': `hsl(${hue(name)} 70% var(--tag-ink-l))`,
    } as CSSProperties;
    const classes = cn(
        'inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-xs/5 font-medium whitespace-nowrap ring-1 ring-inset',
        'bg-[color-mix(in_oklab,var(--tag)_14%,transparent)] text-[var(--tag-ink)] ring-[color-mix(in_oklab,var(--tag)_30%,transparent)]',
        active && 'ring-[var(--tag)]',
    );

    return onClick ? (
        <button type="button" onClick={onClick} className={classes} style={style}>
            {name}
        </button>
    ) : (
        <span className={cn(classes, onRemove && 'max-w-full pr-1')} style={style}>
            <span className={cn(onRemove && 'min-w-0 truncate')}>{name}</span>
            {onRemove && (
                <button
                    type="button"
                    aria-label={`Remove ${name}`}
                    onClick={onRemove}
                    className="flex shrink-0 items-center justify-center rounded-full p-0.5 hover:bg-hover pointer-coarse:-my-1 pointer-coarse:size-11"
                >
                    <Icon name="close" size={12} />
                </button>
            )}
        </span>
    );
}
