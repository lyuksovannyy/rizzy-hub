import type { CSSProperties, ReactNode } from 'react';

export type Tone = 'neutral' | 'accent' | 'success' | 'warning' | 'danger' | 'info';

const tones: Record<Tone, string> = {
    neutral: 'border-line-strong text-fg-muted',
    accent: 'border-accent-ink/40 bg-accent/10 text-accent-ink',
    success: 'border-success/40 bg-success/10 text-success',
    warning: 'border-warning/40 bg-warning/10 text-warning',
    danger: 'border-danger/40 bg-danger/10 text-danger',
    info: 'border-info/40 bg-info/10 text-info',
};

const base = 'inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-xs font-medium whitespace-nowrap';

export default function Badge({ tone = 'neutral', children }: { tone?: Tone; children: ReactNode }) {
    return <span className={`${base} ${tones[tone]}`}>{children}</span>;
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

export function TagBadge({ name, onClick, active }: { name: string; onClick?: () => void; active?: boolean }) {
    // The text lightness comes from the theme (--tag-ink-l) so every hue stays above 4.5:1.
    const style = {
        '--tag': `hsl(${hue(name)} 65% 55%)`,
        '--tag-ink': `hsl(${hue(name)} 70% var(--tag-ink-l))`,
    } as CSSProperties;
    const classes = `${base} border-[color-mix(in_oklab,var(--tag)_40%,transparent)] bg-[color-mix(in_oklab,var(--tag)_14%,transparent)] text-[var(--tag-ink)] ${active ? 'ring-1 ring-[var(--tag)]' : ''}`;

    return onClick ? (
        <button type="button" onClick={onClick} className={classes} style={style}>
            {name}
        </button>
    ) : (
        <span className={classes} style={style}>
            {name}
        </span>
    );
}
