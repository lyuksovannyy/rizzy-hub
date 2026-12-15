import { mergeProps } from '@base-ui/react/merge-props';
import { useRender } from '@base-ui/react/use-render';
import { cva } from 'class-variance-authority';
import type { VariantProps } from 'class-variance-authority';

import { cn } from '@/lib/utils';

const badgeVariants = cva(
    'inline-flex w-fit shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-xs/5 font-medium whitespace-nowrap ring-1 ring-inset',
    {
        variants: {
            tone: {
                neutral: 'bg-surface text-fg-muted ring-line-strong',
                accent: 'bg-accent/10 text-accent-ink ring-accent-ink/25',
                success: 'bg-success/10 text-success ring-success/25',
                warning: 'bg-warning/10 text-warning ring-warning/25',
                danger: 'bg-danger/10 text-danger ring-danger/25',
                info: 'bg-info/10 text-info ring-info/25',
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
