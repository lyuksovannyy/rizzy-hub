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
            plain: 'tap justify-center p-1.5 text-fg-muted hover:bg-surface-2 hover:text-fg aria-expanded:bg-surface-2 aria-expanded:text-fg',
        },
        size: {
            default: '',
            sm: 'gap-1.5 px-2.5 py-1 text-xs/5',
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
