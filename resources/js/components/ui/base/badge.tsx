import { mergeProps } from '@base-ui/react/merge-props';
import { useRender } from '@base-ui/react/use-render';
import { cva } from 'class-variance-authority';
import type { VariantProps } from 'class-variance-authority';

import { cn } from '@/lib/utils';

const badgeVariants = cva(
    'inline-flex w-fit shrink-0 items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs/[18px] font-medium whitespace-nowrap',
    {
        variants: {
            tone: {
                neutral: 'bg-surface-2 text-fg-muted',
                // The owner picks the accent, so its ink is only just legible on plain surfaces; a tint needs a bit more.
                accent: 'bg-accent/12 text-[color-mix(in_oklab,var(--accent-ink)_88%,var(--fg))]',
                success: 'bg-success/12 text-success',
                warning: 'bg-warning/12 text-warning',
                danger: 'bg-danger/12 text-danger',
                info: 'bg-info/12 text-info',
            },
        },
        defaultVariants: { tone: 'neutral' },
    },
);

function Badge({
    className,
    tone,
    render,
    ...props
}: useRender.ComponentProps<'span'> & VariantProps<typeof badgeVariants>) {
    return useRender({
        defaultTagName: 'span',
        props: mergeProps<'span'>({ className: cn(badgeVariants({ tone }), className) }, props),
        render,
        state: { slot: 'badge', tone },
    });
}

export { Badge, badgeVariants };
