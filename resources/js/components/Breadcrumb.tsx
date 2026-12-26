import { Link } from '@inertiajs/react';
import { useLayoutEffect, useRef, useState } from 'react';
import type { MouseEvent, ReactNode } from 'react';

import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
} from '@/components/ui/base/dropdown-menu';
import Icon from '@/components/ui/Icon';
import { phoneQuery, useMedia } from '@/lib/media';
import { unlockFirst } from '@/lib/unlock';
import { cn } from '@/lib/utils';

/** One step of a page's trail. The last one is the page itself and needs no link. */
export type Crumb = { label: string; href?: string };

/** More nested pages than this, and the ones between the section and the page fold into a menu. */
const MAX_NESTED = 3;

/** The page's own name keeps this much of its width, in rem; before it loses more, the steps before it go. */
const NAME = 10;

/**
 * The top bar's trail: the section's icon and name, then each page under it. A long trail or a
 * narrow bar folds the middle into a "…" menu before the last label truncates. A phone, and a bar
 * filled by large text, has room for the page's own name and one step up.
 */
export default function Breadcrumb({
    icon,
    section,
    crumbs,
    path,
    locked,
}: {
    icon: ReactNode;
    section: Crumb;
    crumbs: Crumb[];
    /** The page's path: the last step is the current page unless it links somewhere else. */
    path: string;
    locked: boolean;
}) {
    const list = useRef<HTMLOListElement>(null);
    const ruler = useRef<HTMLOListElement>(null);
    const [fit, setFit] = useState<'full' | 'folded' | 'name'>('full');
    const phone = useMedia(phoneQuery);
    const labels = [section.label, ...crumbs.map((crumb) => crumb.label)].join('\n');

    // The full trail is laid out once off screen; when it is wider than the bar, the middle folds.
    useLayoutEffect(() => {
        const room = list.current;
        const full = ruler.current;
        if (!room || !full) {
            return;
        }
        const measure = () => {
            const steps = [...full.children].map((step) => step.getBoundingClientRect().width);
            const rem = parseFloat(getComputedStyle(document.documentElement).fontSize);
            const name = Math.min(steps.at(-1)!, NAME * rem);
            // The section, the "…" menu when it hides something, and the name.
            const least = steps[0] + (steps.length > 2 ? 4 * rem : 0) + name;
            const width = room.clientWidth;
            setFit(full.scrollWidth <= width ? 'full' : least <= width || steps.length < 2 ? 'folded' : 'name');
        };
        measure();
        const observer = new ResizeObserver(measure);
        observer.observe(room);
        // Also the ruler: a web font that loads late changes the trail's width, not the bar's.
        observer.observe(full);
        return () => observer.disconnect();
    }, [labels, phone, fit]);

    const last = crumbs.length - 1;
    const fold = crumbs.length > MAX_NESTED || (fit !== 'full' && crumbs.length > 1);
    const hidden = fold ? crumbs.slice(0, last) : [];
    const shown = fold ? crumbs.slice(last) : crumbs;
    // A locked page's trail stops at its section, which is then a way out rather than the page itself.
    const here = (crumb: Crumb) => !crumb.href || crumb.href === path;
    const follow = (href: string) => (event: MouseEvent<Element>) => unlockFirst(event, locked && href !== '/');

    const up = [section, ...crumbs.slice(0, last)].findLast(({ href }) => href && href !== path);
    /* Only measured: the whole trail on one line, as it would look unfolded. */
    const whole = (
        <ol
            ref={ruler}
            aria-hidden
            inert
            className="invisible absolute top-1 left-1 flex w-max items-center gap-1.5 text-sm whitespace-nowrap"
        >
            <li className="flex items-center gap-2 px-1.5">
                <span className="size-4" />
                {section.label}
            </li>
            {crumbs.map((crumb, index) => (
                <li key={index} className="flex items-center gap-1.5">
                    <Icon name="chevronRight" size={14} />
                    <span className={cn('px-1.5', index < crumbs.length - 1 ? 'max-w-48 truncate' : 'font-medium')}>
                        {crumb.label}
                    </span>
                </li>
            ))}
        </ol>
    );
    // The padding, taken back by the margin, leaves room for focus rings inside the clipped area.
    const frame = 'relative -m-1 min-w-0 flex-1 overflow-hidden p-1';

    if ((phone || fit === 'name') && last >= 0) {
        return (
            <nav aria-label="Breadcrumb" className={frame}>
                <ol ref={list} className="flex min-w-0 items-center text-sm">
                    {up?.href && (
                        <li className="shrink-0">
                            <Link
                                href={up.href}
                                onClick={follow(up.href)}
                                aria-label={`Up to ${up.label}`}
                                className="tap min-h-8 justify-center px-1.5 text-fg-muted hover:bg-hover hover:text-fg max-[22rem]:px-0"
                            >
                                <Icon name="chevronRight" className="rotate-180" />
                            </Link>
                        </li>
                    )}
                    <li className="flex min-w-0 items-center">
                        <CrumbLink crumb={crumbs[last]} current={here(crumbs[last])} onClick={follow} />
                    </li>
                </ol>
                {whole}
            </nav>
        );
    }

    return (
        <nav aria-label="Breadcrumb" className={frame}>
            <ol ref={list} className="flex min-w-0 items-center gap-1.5 text-sm">
                <Step last={crumbs.length === 0} first>
                    <SectionCrumb
                        icon={icon}
                        crumb={section}
                        current={crumbs.length === 0 && here(section)}
                        onClick={follow}
                    />
                </Step>
                {hidden.length > 0 && (
                    <Step>
                        <HiddenPages trigger={<Icon name="more" />} pages={hidden} follow={follow} />
                    </Step>
                )}
                {shown.map((crumb, index) => {
                    const last = index === shown.length - 1;
                    return (
                        <Step key={index} last={last}>
                            <CrumbLink crumb={crumb} current={last && here(crumb)} onClick={follow} />
                        </Step>
                    );
                })}
            </ol>
            {whole}
        </nav>
    );
}

/** The folded pages, in order, as links in a menu. */
function HiddenPages({
    trigger,
    pages,
    follow,
}: {
    trigger: ReactNode;
    pages: Crumb[];
    follow: (href: string) => (event: MouseEvent<Element>) => void;
}) {
    return (
        <DropdownMenu>
            <DropdownMenuTrigger
                aria-label="Show hidden pages"
                title="Show hidden pages"
                className="tap min-h-8 min-w-8 justify-center rounded-md px-1.5 text-fg-muted hover:bg-hover hover:text-fg aria-expanded:bg-hover aria-expanded:text-fg"
            >
                {trigger}
            </DropdownMenuTrigger>
            <DropdownMenuContent align="start" aria-label="Hidden pages" className="max-w-80">
                {pages.map((crumb, index) => (
                    <DropdownMenuItem
                        key={index}
                        render={crumb.href ? <Link href={crumb.href} onClick={follow(crumb.href)} /> : undefined}
                        disabled={!crumb.href}
                    >
                        <span className="min-w-0 truncate" title={crumb.label}>
                            {crumb.label}
                        </span>
                    </DropdownMenuItem>
                ))}
            </DropdownMenuContent>
        </DropdownMenu>
    );
}

/** A list item with the separator before it; the last one may shrink and truncate. */
function Step({ first = false, last = false, children }: { first?: boolean; last?: boolean; children: ReactNode }) {
    return (
        <li className={cn('flex items-center gap-1.5', last ? 'min-w-0' : 'shrink-0')}>
            {!first && (
                <span aria-hidden className="text-fg-subtle">
                    <Icon name="chevronRight" size={14} />
                </span>
            )}
            {children}
        </li>
    );
}

/** As tall as the top bar's other buttons; `.tap` makes it a full 44px target on touch. */
const linkClass = 'tap min-h-8 gap-2 px-1.5 text-fg-muted hover:bg-hover hover:text-fg';

function SectionCrumb({
    icon,
    crumb,
    current,
    onClick,
}: {
    icon: ReactNode;
    crumb: Crumb;
    current: boolean;
    onClick: (href: string) => (event: MouseEvent<Element>) => void;
}) {
    const body = (
        <>
            {icon}
            <span className="min-w-0 truncate">{crumb.label}</span>
        </>
    );

    if (current || !crumb.href) {
        return (
            <span
                aria-current={current ? 'page' : undefined}
                className="flex min-h-8 min-w-0 items-center gap-2 px-1.5 font-medium text-fg"
                title={crumb.label}
            >
                {body}
            </span>
        );
    }

    return (
        <Link href={crumb.href} onClick={onClick(crumb.href)} className={linkClass} title={crumb.label}>
            {body}
        </Link>
    );
}

function CrumbLink({
    crumb,
    current,
    onClick,
}: {
    crumb: Crumb;
    current: boolean;
    onClick: (href: string) => (event: MouseEvent<Element>) => void;
}) {
    if (current || !crumb.href) {
        return (
            <span
                aria-current={current ? 'page' : undefined}
                className={cn(
                    'flex min-h-8 min-w-0 items-center px-1.5',
                    current ? 'font-medium text-fg' : 'max-w-48 text-fg-muted',
                )}
                title={crumb.label}
            >
                <span className="min-w-0 truncate">{crumb.label}</span>
            </span>
        );
    }

    return (
        <Link href={crumb.href} onClick={onClick(crumb.href)} className={cn(linkClass, 'max-w-48')} title={crumb.label}>
            <span className="min-w-0 truncate">{crumb.label}</span>
        </Link>
    );
}
