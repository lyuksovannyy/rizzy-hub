import { Link } from '@inertiajs/react';
import type { ButtonHTMLAttributes, ReactNode } from 'react';

import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';

type Variant = 'primary' | 'ghost' | 'danger';

const variants: Record<Variant, string> = { primary: 'btn', ghost: 'btn-ghost', danger: 'btn-danger' };

type Props = ButtonHTMLAttributes<HTMLButtonElement> & {
    variant?: Variant;
    icon?: IconName;
    /** Renders an Inertia link styled as a button. */
    href?: string;
    children?: ReactNode;
};

export default function Button({ variant = 'primary', icon, href, className, children, ...button }: Props) {
    const classes = `${variants[variant]} ${className ?? ''}`;
    const content = (
        <>
            {icon && <Icon name={icon} />}
            {children}
        </>
    );

    if (href !== undefined) {
        return (
            <Link href={href} className={classes}>
                {content}
            </Link>
        );
    }

    return (
        <button className={classes} {...button}>
            {content}
        </button>
    );
}
