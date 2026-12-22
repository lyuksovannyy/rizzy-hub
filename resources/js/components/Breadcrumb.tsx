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
import { unlockFirst } from '@/lib/unlock';
import { cn } from '@/lib/utils';

/** One step of a page's trail. The last one is the page itself and needs no link. */
export type Crumb = { label: string; href?: string };

/** More nested pages than this, and the ones between the section and the page fold into a menu. */
const MAX_NESTED = 3;

const phoneQuery = '(max-width: 39.99rem)';

/**
 * The top bar's trail: the section's icon and name, then each page under it. Long trails, a
 * narrow bar and phones fold the middle into a "…" menu before the last label truncates.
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
    const box = useRef<HTMLElement>(null);
    const ruler = useRef<HTMLOListElement>(null);
    const [squeezed, setSqueezed] = useState(false);
    const [phone, setPhone] = useState(false);
    const labels = [section.label, ...crumbs.map((crumb) => crumb.label)].join('\n');

    // The full trail is laid out once off screen; when it is wider than the bar, the middle folds.
    useLayoutEffect(() => {
        const nav = box.current;
        const full = ruler.current;
        if (!nav || !full) {
            return;
        }
        const query = matchMedia(phoneQuery);
        const measure = () => {
            setPhone(query.matches);
            setSqueezed(full.scrollWidth > nav.clientWidth);
        };
        measure();
        const observer = new ResizeObserver(measure);
        observer.observe(nav);
        query.addEventListener('change', measure);
        return () => {
            observer.disconnect();
            query.removeEventListener('change', measure);
        };
    }, [labels]);

    const last = crumbs.length - 1;
    const fold = crumbs.length > MAX_NESTED || ((squeezed || phone) && crumbs.length > 1);
    const hidden = fold ? crumbs.slice(0, last) : [];
    const shown = fold ? crumbs.slice(last) : crumbs;
    // On a phone the section's icon opens the menu itself, so the page's own name keeps the room.
    const sectionInMenu = phone && hidden.length > 0;
    // A locked page's trail stops at its section, which is then a way out rather than the page itself.
    const here = (crumb: Crumb) => !crumb.href || crumb.href === path;
    const follow = (href: string) => (event: MouseEvent<Element>) => unlockFirst(event, locked && href !== '/');

    return (
        <nav ref={box} aria-label="Breadcrumb" className="relative min-w-0 flex-1 overflow-hidden">
            <ol className="flex min-w-0 items-center gap-1.5 text-sm">
                {sectionInMenu ? (
                    <Step first>
                        <HiddenPages trigger={icon} pages={[section, ...hidden]} follow={follow} sectionIcon={icon} />
                    </Step>
                ) : (
                    <Step last={crumbs.length === 0} first>
                        <SectionCrumb
                            icon={icon}
                            crumb={section}
                            current={crumbs.length === 0 && here(section)}
                            onClick={follow}
                        />
                    </Step>
                )}
                {hidden.length > 0 && !sectionInMenu && (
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
            {/* Only measured: the whole trail on one line, as it would look unfolded. */}
            <ol
                ref={ruler}
                aria-hidden
                inert
                className="invisible absolute top-0 left-0 flex w-max items-center gap-1.5 text-sm whitespace-nowrap"
            >
                <li className="flex items-center gap-2 px-1">
                    <span className="size-4" />
                    {section.label}
                </li>
                {crumbs.map((crumb, index) => (
                    <li key={index} className="flex items-center gap-1.5">
                        <Icon name="chevronRight" size={14} />
                        <span className={cn('px-1', index < crumbs.length - 1 && 'max-w-48 truncate')}>
                            {crumb.label}
                        </span>
                    </li>
                ))}
            </ol>
        </nav>
    );
}

/** The folded pages, in order, as links in a menu. The section, when it is folded too, keeps its icon. */
function HiddenPages({
    trigger,
    pages,
    follow,
    sectionIcon,
}: {
    trigger: ReactNode;
    pages: Crumb[];
    follow: (href: string) => (event: MouseEvent<Element>) => void;
    sectionIcon?: ReactNode;
}) {
    return (
        <DropdownMenu>
            <DropdownMenuTrigger
                aria-label="Show hidden pages"
                title="Show hidden pages"
                className="tap justify-center rounded-md px-1.5 text-fg-muted hover:bg-hover hover:text-fg aria-expanded:bg-hover aria-expanded:text-fg"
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
                        {index === 0 && sectionIcon}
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

const linkClass = 'rounded-md px-1 text-fg-muted hover:text-fg focus-visible:outline-2 focus-visible:outline-fg/30';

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
            {/* On phones the section shows as its icon alone, so the page's own name has the room. */}
            <span className="truncate max-sm:sr-only">{crumb.label}</span>
        </>
    );

    if (current || !crumb.href) {
        return (
            <span
                aria-current={current ? 'page' : undefined}
                className="flex min-w-0 items-center gap-2 px-1 font-medium text-fg"
                title={crumb.label}
            >
                {body}
            </span>
        );
    }

    return (
        <Link
            href={crumb.href}
            onClick={onClick(crumb.href)}
            className={cn(linkClass, 'flex items-center gap-2')}
            title={crumb.label}
        >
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
                className={cn('block min-w-0 truncate px-1', current ? 'font-medium text-fg' : 'text-fg-muted')}
                title={crumb.label}
            >
                {crumb.label}
            </span>
        );
    }

    return (
        <Link
            href={crumb.href}
            onClick={onClick(crumb.href)}
            className={cn(linkClass, 'block max-w-48 truncate')}
            title={crumb.label}
        >
            {crumb.label}
        </Link>
    );
}
