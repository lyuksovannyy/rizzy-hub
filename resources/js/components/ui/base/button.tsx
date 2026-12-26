import { Button as ButtonPrimitive } from '@base-ui/react/button';
import { cva } from 'class-variance-authority';
import type { VariantProps } from 'class-variance-authority';

import { cn } from '@/lib/utils';

/*
 * The variants are the .btn classes in app.css, so links styled as buttons (className="btn-ghost")
 * and these components can never drift apart.
 */
const buttonVariants = cva('', {
    variants: {
        variant: {
            default: 'btn',
            secondary: 'btn-ghost',
            destructive: 'btn-danger',
            plain: 'tap justify-center rounded-[calc(var(--radius)*1.25)] p-1.5 text-fg-muted hover:bg-hover hover:text-fg aria-expanded:bg-hover aria-expanded:text-fg',
        },
        size: {
            default: '',
            sm: 'min-h-7 gap-1.5 px-3 py-1 text-[0.8125rem]/5',
        },
    },
    defaultVariants: { variant: 'default', size: 'default' },
});

function Button({ className, variant, size, ...props }: ButtonPrimitive.Props & VariantProps<typeof buttonVariants>) {
    return (
        <ButtonPrimitive data-slot="button" className={cn(buttonVariants({ variant, size }), className)} {...props} />
    );
}

export { Button, buttonVariants };
