import { Link } from '@inertiajs/react';

import Breakable from '@/components/ui/Breakable';
import EntityIcon from '@/components/ui/EntityIcon';
import type { IconFallback } from '@/components/ui/EntityIcon';
import { colorClass } from '@/lib/entityIcon';
import { cn } from '@/lib/utils';
import type { Look } from '@/types/look';

/** A project, service or server as its owner made it look: its icon, then its name in its colour. */
export default function EntityName({
    name,
    look,
    fallback,
    href,
    size = 16,
    strong,
}: {
    name: string;
    look?: Partial<Look> | null;
    fallback: IconFallback;
    href?: string | null;
    size?: number;
    strong?: boolean;
}) {
    const color = look?.color;
    const content = (
        <>
            {/* As high as one line, so the icon stays beside the first one when the name wraps. */}
            <span className="flex h-lh shrink-0 items-center">
                <EntityIcon icon={look?.icon} color={color} fallback={fallback} size={size} />
            </span>
            <span
                className={cn(
                    'min-w-0 self-baseline',
                    (color && colorClass[color]) || 'text-fg',
                    strong && 'font-medium',
                    href && 'decoration-fg-subtle underline-offset-4 group-hover/name:underline',
                )}
            >
                <Breakable>{name}</Breakable>
            </span>
        </>
    );
    const classes = 'inline-flex max-w-full min-w-0 gap-1.5';

    return href ? (
        // Above the link a card stretches over itself.
        <Link href={href} className={cn('group/name relative z-1', classes)}>
            {content}
        </Link>
    ) : (
        <span className={classes}>{content}</span>
    );
}
