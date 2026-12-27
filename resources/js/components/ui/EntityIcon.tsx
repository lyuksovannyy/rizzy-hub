import { useState } from 'react';
import type { ReactNode } from 'react';

import Icon, { BrandIcon, isIconName, Logo } from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import { colorClass, drawableIcon } from '@/lib/entityIcon';
import { cn } from '@/lib/utils';
import type { EntityColor } from '@/types/look';

/** What stands in when nobody chose an icon, or the chosen one can't be drawn. */
export type IconFallback = IconName | `brand:${string}`;

/**
 * The icon of a project, service, server or container: one of the hub's, a product's logo or a
 * picture, in the person's colour where it has none of its own. The name always stands beside it.
 */
export default function EntityIcon({
    icon,
    color,
    fallback,
    size = 16,
    className,
}: {
    icon: string | null | undefined;
    color?: EntityColor | null;
    fallback: IconFallback;
    size?: number;
    className?: string;
}) {
    const look = { size, className: cn('shrink-0', color && colorClass[color], className) };
    const otherwise = isIconName(fallback) ? (
        <Icon name={fallback} {...look} />
    ) : (
        <BrandIcon name={fallback.replace(/^brand:/, '')} {...look} />
    );
    const drawn = drawableIcon(icon);

    if (drawn?.kind === 'hub' && isIconName(drawn.name)) return <Icon name={drawn.name} {...look} />;
    if (drawn?.kind === 'brand') return <Logo name={drawn.name} otherwise={otherwise} {...look} />;
    // The key forgets that the picture before it could not be loaded.
    if (drawn?.kind === 'image') return <Picture key={drawn.src} src={drawn.src} otherwise={otherwise} {...look} />;
    return otherwise;
}

function Picture({
    src,
    size,
    className,
    otherwise,
}: {
    src: string;
    size: number;
    className: string;
    otherwise: ReactNode;
}) {
    const [failed, setFailed] = useState(false);
    if (failed) return otherwise;

    return (
        <img
            src={src}
            alt=""
            aria-hidden
            loading="lazy"
            // Where it is kept has no business knowing which hub shows it.
            referrerPolicy="no-referrer"
            className={cn('rounded-sm object-contain', className)}
            style={{ width: `${size / 16}rem`, height: `${size / 16}rem` }}
            onError={() => setFailed(true)}
        />
    );
}
