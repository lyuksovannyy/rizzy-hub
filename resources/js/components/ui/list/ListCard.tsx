import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { cn } from '@/lib/utils';

/** The title's target is the whole card, and so is its focus ring. */
const stretched =
    'after:absolute after:inset-0 after:rounded-2xl focus-visible:outline-none focus-visible:after:outline-2 focus-visible:after:outline-offset-2 focus-visible:after:outline-focus';

/**
 * A card of a list, always built alike: icon, title with a line under it, the row's actions at the end of
 * the head, then the page's own content, and what lines up along the bottom. A link or a button in
 * `children` or `footer` needs `relative` to stay a target of its own.
 */
export default function ListCard({
    icon,
    title,
    subtitle,
    actions,
    children,
    footer,
    href,
    onOpen,
}: {
    icon?: ReactNode;
    title: ReactNode;
    subtitle?: ReactNode;
    /** What `renderCard` is given. */
    actions: ReactNode;
    children?: ReactNode;
    footer?: ReactNode;
    /** Where the card leads: a page of the hub, or with `https://` another site, in a new tab. */
    href?: string | null;
    /** Instead of a page: what a press on the card opens. */
    onOpen?: () => void;
}) {
    return (
        <article
            className={cn('card relative flex h-full flex-col gap-3 text-sm', (href || onOpen) && 'card-interactive')}
        >
            {/* With large text there is no room for a name beside the buttons, so they go below it. */}
            <div className="flex flex-wrap items-start gap-3">
                <div className="flex min-w-0 flex-1 basis-40 items-start gap-3 self-center">
                    {icon && <span className="mt-0.5 flex shrink-0">{icon}</span>}
                    <div className="min-w-0 flex-1 self-center">
                        <h2 className="text-base font-medium wrap-anywhere">
                            <Title href={href} onOpen={onOpen}>
                                {title}
                            </Title>
                        </h2>
                        {subtitle && <div className="text-xs text-fg-muted">{subtitle}</div>}
                    </div>
                </div>
                {actions && (
                    <div className="relative z-1 -my-1 ml-auto shrink-0 pointer-coarse:-my-2.5 has-data-[slot=dropdown-menu-trigger]:-mr-1">
                        {actions}
                    </div>
                )}
            </div>
            {children}
            {footer && <div className="card-foot mt-auto">{footer}</div>}
        </article>
    );
}

function Title({ href, onOpen, children }: { href?: string | null; onOpen?: () => void; children: ReactNode }) {
    if (href && /^https?:/.test(href)) {
        return (
            <a href={href} target="_blank" rel="noreferrer" data-stretched className={stretched}>
                {children}
                <span className="sr-only"> (opens in a new tab)</span>
            </a>
        );
    }
    if (href) {
        return (
            <Link href={href} data-stretched className={stretched}>
                {children}
            </Link>
        );
    }
    if (!onOpen) return children;
    return (
        <button type="button" onClick={onOpen} data-stretched className={cn('text-left', stretched)}>
            {children}
        </button>
    );
}
