import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { Button as BaseButton, buttonVariants } from '@/components/ui/base/button';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

type Variant = 'primary' | 'ghost' | 'danger';

const variants = { primary: 'default', ghost: 'secondary', danger: 'destructive' } as const;

type Props = Omit<React.ComponentProps<typeof BaseButton>, 'className' | 'children' | 'variant' | 'size'> & {
    variant?: Variant;
    size?: 'default' | 'sm';
    icon?: IconName;
    /** Renders an Inertia link styled as a button. */
    href?: string;
    /** Disables the button and says why on hover; pair it with a visible <Reason> for touch. */
    reason?: string | null;
    className?: string;
    children?: ReactNode;
};

/** What a link takes over from a button: its name, its tooltip, its click. Not `type` or `disabled`. */
const linkProps = (props: object) =>
    Object.fromEntries(Object.entries(props).filter(([name]) => /^(aria-.+|data-.+|id|title|onClick)$/.test(name)));

export default function Button({
    variant = 'primary',
    size,
    icon,
    href,
    reason,
    className,
    children,
    ...button
}: Props) {
    const content = (
        <>
            {icon && <Icon name={icon} />}
            {children}
        </>
    );

    if (href !== undefined) {
        return (
            <Link
                {...linkProps(button)}
                href={href}
                className={cn(buttonVariants({ variant: variants[variant], size }), className)}
            >
                {content}
            </Link>
        );
    }

    return (
        <BaseButton
            // Base UI defaults to type="button"; keep the native default so a Button still submits its form.
            type="submit"
            {...button}
            variant={variants[variant]}
            size={size}
            className={className}
            disabled={button.disabled || !!reason}
            // A button busy with what it was pressed for must not drop the focus out of its dialog.
            focusableWhenDisabled
            title={reason ?? button.title}
        >
            {content}
        </BaseButton>
    );
}
