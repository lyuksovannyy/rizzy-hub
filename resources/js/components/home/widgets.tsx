import { Link, router, useForm, usePage } from '@inertiajs/react';
import { createContext, useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode, Ref } from 'react';

import Badge from '@/components/ui/Badge';
import type { Tone } from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import EntityIcon from '@/components/ui/EntityIcon';
import Dialog from '@/components/ui/Dialog';
import WholeRows from '@/components/home/WholeRows';
import WidgetMenu from '@/components/home/WidgetMenu';
import type { MenuAnchor, MenuEntry } from '@/components/home/WidgetMenu';
import FitRow from '@/components/ui/FitRow';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import OptionList from '@/components/ui/OptionList';
import SearchField from '@/components/ui/SearchField';
import { CountOf } from '@/components/ui/StatusCounts';
import Status, { isAlarming, StatusIcon, stateOf, statusLabel } from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { confirm } from '@/lib/confirm';
import { colorClass } from '@/lib/entityIcon';
import { DISK_FULL } from '@/lib/figures';
import { appHits, pages, search, useNamed } from '@/lib/search';
import type { Hit } from '@/lib/search';
import { requestUnlock, unlockFirst, useUnlocked } from '@/lib/unlock';
import { useOptions } from '@/lib/useOptions';
import { cn } from '@/lib/utils';
import { isInTrouble, summarise } from '@/lib/workload';
import type { Service, SharedProps } from '@/types';
import type { Look } from '@/types/look';

export interface Bookmark {
    uuid: string;
    title: string;
    url: string;
    category: string;
    icon: string | null;
}

export interface Panel {
    uuid: string;
    title: string;
    url: string;
    height: number;
}

export interface HostStats {
    hostname: string;
    uptime_secs: number;
    load: [number, number, number];
    cpus: number;
    memory_total_bytes: number;
    memory_available_bytes: number;
    disk_total_bytes: number;
    disk_available_bytes: number;
}

export interface ServerRow extends Look {
    uuid: string;
    name: string;
    /** Null while locked when every servers widget hides addresses. */
    host: string | null;
    status: string;
    /** How full its disk is, in percent. */
    disk: number | null;
    checkedAt: string | null;
    createdAt: string;
}

/** The hub's numbers. While locked, those only hidden widgets show are left out. */
export interface Overview {
    projects?: number;
    services?: number;
    fromGit?: number;
    databases?: number;
    running?: number;
    /** The status of every service, in no order. */
    statuses?: string[];
    /** When the oldest look behind these numbers was, once that is too long ago to pass for now. */
    asOf?: string | null;
    /** Deploys on each of the last 14 days, oldest first. */
    deploysPerDay?: number[];
}

/** What a widget keeps back: all of it while locked, or a servers widget's addresses. */
export type Privacy = 'hidden' | 'addresses' | 'addresses_always';

export interface RecentDeployment {
    id: number;
    action: string;
    status: string;
    created_at: string;
    service: { uuid: string; name: string; project: string | null } & Look;
}

const gib = (bytes: number) => (bytes / 1024 ** 3).toFixed(1);

function uptime(seconds: number): string {
    const days = Math.floor(seconds / 86400);
    const hours = Math.floor((seconds % 86400) / 3600);
    return days > 0 ? `${days}d ${hours}h` : `${hours}h ${Math.floor((seconds % 3600) / 60)}m`;
}

function groupBy<T>(items: T[], key: (item: T) => string): [string, T[]][] {
    const groups = new Map<string, T[]>();
    for (const item of items) {
        groups.set(key(item), [...(groups.get(key(item)) ?? []), item]);
    }
    return [...groups.entries()];
}

/** Whether the widget around shows its own title; its customize menu can turn that off. */
export const TitleShown = createContext(true);

/** A widget's title row, the same in every card. With the title off, its buttons stay. */
export function WidgetHeading({ title, children }: { title: string; children?: ReactNode }) {
    const shown = useContext(TitleShown);
    if (!shown) {
        // Out of the flow, so a hidden title leaves no empty row; its buttons sit in the card's corner.
        return (
            <>
                <h2 className="sr-only">{title}</h2>
                {children && (
                    <div className="absolute top-2.5 right-2.5 z-10 flex items-center gap-0.5">{children}</div>
                )}
            </>
        );
    }
    return (
        <div className="flex min-h-8 shrink-0 items-center justify-between gap-2">
            <h2 className="truncate text-base font-medium">{title}</h2>
            {children && <div className="flex shrink-0 items-center gap-0.5">{children}</div>}
        </div>
    );
}

/** The small label stat cards and groups use. */
function Caption({ children, className }: { children: ReactNode; className?: string }) {
    return <div className={cn('text-xs font-medium text-fg-muted', className)}>{children}</div>;
}

/** Quiet icon buttons that show when the card is hovered or focused, as in the design. */
function HoverButton({
    label,
    icon,
    pressed,
    onClick,
    ref,
}: {
    label: string;
    icon: IconName;
    /** For one that switches something on; it stays in view while that is on. */
    pressed?: boolean;
    onClick: (button: HTMLElement) => void;
    ref?: Ref<HTMLButtonElement>;
}) {
    return (
        <button
            ref={ref}
            type="button"
            aria-label={label}
            aria-pressed={pressed}
            title={label}
            onClick={(event) => onClick(event.currentTarget)}
            className="tap size-7.5 justify-center rounded-lg text-fg-muted opacity-0 aria-pressed:bg-surface-2 aria-pressed:text-fg aria-pressed:opacity-100 group-focus-within/card:opacity-100 group-hover/card:opacity-100 hover:bg-hover hover:text-fg focus-visible:opacity-100 pointer-coarse:opacity-100"
        >
            <Icon name={icon} size={16} />
        </button>
    );
}

// ---------------------------------------------------------------- Search

type PanelHit = Hit & { external: boolean };

/** The hub page a path belongs to, for its icon. */
function pageFor(path: string) {
    return pages.find((page) => page.href !== '/' && path.startsWith(page.href));
}

const questionWords = /^(how|what|why|when|where|who|which|can|is|are|does|do)\b/i;

export type SearchScope = 'both' | 'panel' | 'web';
export type Engine = 'google' | 'duckduckgo' | 'bing' | 'brave' | 'startpage';

/** Twin of the engine names HomeWidget accepts in src/models/home_widget.rs. */
export const engines: Record<Engine, { label: string; url: string }> = {
    google: { label: 'Google', url: 'https://www.google.com/search?q={query}' },
    duckduckgo: { label: 'DuckDuckGo', url: 'https://duckduckgo.com/?q={query}' },
    bing: { label: 'Bing', url: 'https://www.bing.com/search?q={query}' },
    brave: { label: 'Brave Search', url: 'https://search.brave.com/search?q={query}' },
    startpage: { label: 'Startpage', url: 'https://www.startpage.com/sp/search?query={query}' },
};

/**
 * Searches this hub's pages, bookmarks and services, the web, or both. With both, a question
 * or a query nothing here matches goes to the web first.
 */
export function SearchWidget({
    searchUrl,
    scope: chosenScope,
    engine,
    bookmarks,
    services,
    autoFocus,
    preview,
    plain = false,
}: {
    /** The account's search address from Settings, used when the widget names no engine. */
    searchUrl: string;
    scope: SearchScope;
    engine: Engine | null;
    bookmarks: Bookmark[];
    services: Service[];
    autoFocus: boolean;
    /** While customizing, the field is a picture of itself. */
    preview: boolean;
    /** The widget's background is off, and with it the field's edge and fill. */
    plain?: boolean;
}) {
    const { apps } = usePage<SharedProps>().props;
    const [query, setQuery] = useState('');
    const [isUsed, setIsUsed] = useState(!autoFocus);
    const [open, setOpen] = useState(false);
    const scope = chosenScope;
    const webUrl = engine ? engines[engine].url : searchUrl;
    const unlocked = useUnlocked();
    // Asked for once the field is in use, and only while unlocked: the names are private before that.
    const named = useNamed(unlocked && open && scope !== 'web');

    const index = useMemo<PanelHit[]>(
        () => [
            ...[...named, ...pages, ...appHits(apps)].map((hit) => ({ ...hit, external: false })),
            ...services.map((service) => ({
                title: service.name,
                sub: `Service · ${service.group}`,
                href: service.url,
                icon: 'containers' as IconName,
                external: true,
            })),
            ...bookmarks.map((bookmark) => ({
                title: nameOf(bookmark),
                sub: `Bookmark · ${shortUrl(bookmark.url)}`,
                href: bookmark.url,
                icon: 'bookmark' as IconName,
                external: !bookmark.url.startsWith('/'),
            })),
        ],
        [apps, named, services, bookmarks],
    );

    const text = query.trim();
    const matches = scope === 'web' || !text ? [] : search(index, text, 6, true);
    const webFirst =
        scope === 'web' ||
        (scope === 'both' &&
            (matches.length === 0 || text.endsWith('?') || questionWords.test(text) || text.split(/\s+/).length >= 4));
    const webRow = scope === 'panel' || !text ? [] : [{ web: true as const }];
    const rows: ({ web: true } | PanelHit)[] = webFirst ? [...webRow, ...matches] : [...matches, ...webRow];
    const showList = open && text !== '' && scope !== 'web';
    // A fixed scope says so; with both, the list under the field shows where each query goes.
    const mode = scope === 'web' ? 'Web' : scope === 'panel' ? 'Panel' : null;

    const go = (row: { web: true } | PanelHit | undefined) => {
        if (!row) {
            return;
        }
        if ('web' in row) {
            window.location.href = webUrl.replace('{query}', encodeURIComponent(text));
        } else if (row.external) {
            window.location.href = row.href;
        } else {
            router.visit(row.href);
        }
    };
    const parts = useOptions({ count: showList ? rows.length : 0, onPick: (index) => go(rows[index]), initial: 0 });

    const placeholder =
        scope === 'web'
            ? `Search ${engine ? engines[engine].label : 'the web'}`
            : scope === 'panel'
              ? 'Search pages, services and bookmarks'
              : 'Search the panel, or ask the web';

    return (
        <form
            role="search"
            className="relative h-full"
            onSubmit={(event) => {
                event.preventDefault();
                go(rows[0]);
            }}
        >
            <SearchField
                {...parts.inputProps}
                name="q"
                data-home-search
                size="large"
                // The page put the focus here by itself, so its ring stays quiet until somebody uses the field.
                className={isUsed ? undefined : 'has-[input:focus]:ring-1'}
                onKeyDown={(event) => {
                    setIsUsed(true);
                    parts.inputProps.onKeyDown(event);
                }}
                onPointerDown={() => setIsUsed(true)}
                plain={plain}
                label={placeholder}
                placeholder={placeholder}
                autoFocus={autoFocus && !preview}
                disabled={preview}
                value={query}
                onChange={(text) => {
                    setQuery(text);
                    parts.setActive(0);
                    setOpen(true);
                }}
                onFocus={() => setOpen(true)}
                onBlur={() => setOpen(false)}
                trailing={
                    mode && (
                        <span className="shrink-0 max-sm:hidden">
                            <Badge>{mode}</Badge>
                        </span>
                    )
                }
            />
            {showList && (
                <OptionList
                    className="popover absolute inset-x-0 top-full z-30 mt-1.5 max-h-80 overflow-y-auto rounded-xl p-1.5"
                    label="Results"
                    parts={parts}
                    groups={[
                        {
                            label:
                                matches.length === 0
                                    ? scope === 'panel'
                                        ? 'Nothing in the panel matches'
                                        : 'Nothing in the panel matches, so this goes to the web'
                                    : webFirst
                                      ? 'Reads like a question, so the web comes first'
                                      : 'In this panel',
                            count: rows.length,
                        },
                    ]}
                    options={rows.map((row, i) => ({
                        key: 'web' in row ? 'web' : `${row.href} ${row.title}`,
                        content: (
                            <>
                                <span className="flex size-7 shrink-0 items-center justify-center rounded-lg border border-line bg-surface-2">
                                    {'web' in row ? (
                                        <Icon name="search" size={14} />
                                    ) : (
                                        <EntityIcon
                                            icon={row.look?.icon}
                                            color={row.look?.color}
                                            fallback={row.icon}
                                            size={14}
                                        />
                                    )}
                                </span>
                                <span className="flex min-w-0 flex-col">
                                    <span className="truncate text-sm font-medium">
                                        {'web' in row ? `Search the web for “${text}”` : row.title}
                                    </span>
                                    <span className="truncate text-xs text-fg-muted">
                                        {'web' in row
                                            ? engine
                                                ? `Opens ${engines[engine].label}`
                                                : 'Opens your search engine'
                                            : row.sub}
                                    </span>
                                </span>
                                {i === parts.active && (
                                    <kbd className="ml-auto shrink-0 font-code text-xs text-fg-muted">Enter</kbd>
                                )}
                            </>
                        ),
                    }))}
                />
            )}
        </form>
    );
}

// ---------------------------------------------------------------- Bookmarks

export type BookmarkSource = 'both' | 'panel' | 'sites';

/** A path in this hub, as opposed to another site. */
function isPanelLink(url: string) {
    return url.startsWith('/');
}

/** A bookmark's name, or its address when it has none. */
function nameOf(bookmark: Pick<Bookmark, 'title' | 'url'>) {
    return bookmark.title || shortUrl(bookmark.url);
}

function shortUrl(url: string) {
    if (isPanelLink(url)) {
        return url;
    }
    try {
        const parsed = new URL(url);
        return parsed.host + (parsed.pathname === '/' ? '' : parsed.pathname);
    } catch {
        return url;
    }
}

/**
 * The user's own icon, else the site's favicon, else the first letter of the title. The browser
 * loads the favicon straight from the site, so the hub itself never fetches an address a user typed.
 */
function Favicon({ bookmark, small = false }: { bookmark: Pick<Bookmark, 'title' | 'url' | 'icon'>; small?: boolean }) {
    const [failed, setFailed] = useState(false);
    const bare = !bookmark.title;
    const page = isPanelLink(bookmark.url) ? (pageFor(bookmark.url) ?? { icon: 'link' as IconName }) : null;
    let origin: string | null = null;
    try {
        origin = page ? null : new URL(bookmark.url).origin;
    } catch {
        origin = null;
    }
    useEffect(() => setFailed(false), [origin]);
    const src = bookmark.icon ?? (origin && !failed ? `${origin}/favicon.ico` : null);

    return (
        <span
            aria-hidden
            className={cn(
                'flex shrink-0 items-center justify-center overflow-hidden font-semibold text-fg',
                // A nameless bookmark is only its icon, so it gets no tile behind it.
                !bare && 'border border-line bg-surface-2',
                small ? 'size-4.5 rounded-[5px] text-[0.625rem]' : 'size-7 rounded-lg text-xs',
            )}
        >
            {src ? (
                <img
                    src={src}
                    alt=""
                    loading="lazy"
                    referrerPolicy="no-referrer"
                    onError={() => setFailed(true)}
                    className={
                        bookmark.icon
                            ? 'size-full object-cover'
                            : bare
                              ? 'size-full object-contain'
                              : small
                                ? 'size-3'
                                : 'size-4'
                    }
                />
            ) : page ? (
                <Icon name={page.icon} size={small ? 11 : 14} />
            ) : (
                (
                    nameOf(bookmark)
                        .replace(/^\/|^www\./, '')
                        .charAt(0) || '?'
                ).toUpperCase()
            )}
        </span>
    );
}

/** Opens a hub path in place and other sites as a normal link. While bookmarks are edited it opens its menu. */
function BookmarkLink({
    bookmark,
    className,
    onContextMenu,
    onEdit,
    children,
}: {
    bookmark: Bookmark;
    className: string;
    onContextMenu?: (event: React.MouseEvent) => void;
    onEdit?: (button: HTMLElement) => void;
    children: ReactNode;
}) {
    const title = bookmark.title ? `${bookmark.title}\n${bookmark.url}` : bookmark.url;
    if (onEdit) {
        return (
            <button
                type="button"
                title={title}
                aria-label={`Edit ${nameOf(bookmark)}`}
                aria-haspopup="menu"
                className={cn(className, editedClass, 'text-left')}
                onClick={(event) => onEdit(event.currentTarget)}
                onContextMenu={onContextMenu}
            >
                {children}
            </button>
        );
    }
    return isPanelLink(bookmark.url) ? (
        <Link
            href={bookmark.url}
            title={title}
            aria-label={nameOf(bookmark)}
            className={className}
            onContextMenu={onContextMenu}
        >
            {children}
        </Link>
    ) : (
        <a
            href={bookmark.url}
            title={title}
            aria-label={nameOf(bookmark)}
            className={className}
            onContextMenu={onContextMenu}
        >
            {children}
        </a>
    );
}

/** What a press changes while bookmarks are edited, instead of opening it. */
const editedClass = 'ring-1 ring-line-strong ring-inset';

type BookmarkMenu = { anchor: MenuAnchor; bookmark: Bookmark } | { anchor: MenuAnchor; group: string };

export function BookmarksWidget({
    bookmarks,
    source,
    minimal,
    separators,
    editable,
}: {
    bookmarks: Bookmark[];
    source: BookmarkSource;
    minimal: boolean;
    /** Groups get a line between them instead of their names. */
    separators: boolean;
    /** Off while customizing, where right-click belongs to the widget itself. */
    editable: boolean;
}) {
    const [dialog, setDialog] = useState<{ bookmark: Bookmark | null; group?: string } | null>(null);
    const [renaming, setRenaming] = useState<string | null>(null);
    const [menu, setMenu] = useState<BookmarkMenu | null>(null);
    /** For a finger or a keyboard without a menu key: a press on a bookmark or a group opens its menu. */
    const [isChanging, setIsChanging] = useState(false);
    const shown = bookmarks.filter((b) =>
        source === 'panel' ? isPanelLink(b.url) : source === 'sites' ? !isPanelLink(b.url) : true,
    );
    const groups = groupBy(shown, (b) => b.category);
    const categories = [...new Set(bookmarks.map((b) => b.category))];

    const removeBookmark = async (bookmark: Bookmark) => {
        if (await confirm(`Remove the bookmark “${nameOf(bookmark)}”?`, { action: 'Remove' })) {
            router.delete(`/bookmarks/${bookmark.uuid}`, { preserveScroll: true });
        }
    };
    const removeGroup = async (group: string) => {
        const count = bookmarks.filter((b) => b.category === group).length;
        const what = count === 1 ? 'its bookmark' : `its ${count} bookmarks`;
        if (await confirm(`Remove the group “${group}” and ${what}?`, { action: 'Remove' })) {
            router.delete('/bookmark-groups', { data: { name: group }, preserveScroll: true });
        }
    };

    // Right-click a bookmark or a group's name for its own menu instead of the browser's, which Shift keeps.
    const opens = (target: { bookmark: Bookmark } | { group: string }) =>
        editable
            ? (event: React.MouseEvent) => {
                  if (event.shiftKey) return;
                  event.preventDefault();
                  event.stopPropagation();
                  setMenu({ anchor: { x: event.clientX, y: event.clientY }, ...target });
              }
            : undefined;

    const menuEntries = (): MenuEntry[] => {
        if (!menu) {
            return [];
        }
        if ('bookmark' in menu) {
            const bookmark = menu.bookmark;
            return [
                { type: 'item', label: 'Edit', icon: 'note', onSelect: () => setDialog({ bookmark }) },
                {
                    type: 'item',
                    label: 'Open in new tab',
                    icon: 'link',
                    onSelect: () => window.open(bookmark.url, '_blank', 'noopener'),
                },
                { type: 'separator' },
                {
                    type: 'item',
                    label: 'Remove',
                    icon: 'delete',
                    danger: true,
                    onSelect: () => removeBookmark(bookmark),
                },
                // With separators the group has no name to right-click, so its options live here too.
                { type: 'separator' },
                { type: 'note', label: `Group · ${bookmark.category}` },
                { type: 'item', label: 'Rename group', icon: 'note', onSelect: () => setRenaming(bookmark.category) },
                {
                    type: 'item',
                    label: 'Remove group',
                    icon: 'delete',
                    danger: true,
                    onSelect: () => removeGroup(bookmark.category),
                },
            ];
        }
        const group = menu.group;
        return [
            {
                type: 'item',
                label: 'Add bookmark here',
                icon: 'add',
                onSelect: () => setDialog({ bookmark: null, group }),
            },
            { type: 'item', label: 'Rename group', icon: 'note', onSelect: () => setRenaming(group) },
            { type: 'separator' },
            { type: 'item', label: 'Remove group', icon: 'delete', danger: true, onSelect: () => removeGroup(group) },
        ];
    };

    const isEditing = editable && isChanging && shown.length > 0;
    const onEdit = (bookmark: Bookmark) =>
        isEditing ? (button: HTMLElement) => setMenu({ anchor: button, bookmark }) : undefined;
    // `className` gives the name and its button one width, so a bar that fits still does while it is edited.
    const groupName = (group: string, className: string) =>
        isEditing ? (
            <button
                type="button"
                aria-label={`Edit the group ${group}`}
                aria-haspopup="menu"
                className={cn('tap min-h-6 text-left hover:bg-hover', editedClass, className)}
                onClick={(event) => setMenu({ anchor: event.currentTarget, group })}
                onContextMenu={opens({ group })}
            >
                <span className="truncate">{group}</span>
            </button>
        ) : (
            <span className={className} onContextMenu={opens({ group })}>
                {group}
            </span>
        );

    const pencil = useRef<HTMLButtonElement>(null);
    const isBusy = menu !== null || dialog !== null || renaming !== null;
    useEffect(() => {
        if (!isEditing || isBusy) return;
        const leave = (event: KeyboardEvent) => {
            // In a field or a layer over the page Escape belongs to that.
            const elsewhere = 'input, textarea, [role="dialog"], [role="alertdialog"], [role="menu"]';
            if (event.key !== 'Escape' || (event.target as Element).closest(elsewhere)) return;
            setIsChanging(false);
            pencil.current?.focus();
        };
        // Before a menu or a dialog closes on it.
        window.addEventListener('keydown', leave, true);
        return () => window.removeEventListener('keydown', leave, true);
    }, [isEditing, isBusy]);
    const hint = (className: string) => (
        <p role="status" className={cn('text-xs text-fg-muted empty:hidden', className)}>
            {isEditing && `Press a bookmark ${separators ? '' : 'or a group '}to change it.`}
        </p>
    );

    const add = editable && (
        <>
            {shown.length > 0 && (
                <HoverButton
                    ref={pencil}
                    label="Edit bookmarks"
                    icon="rename"
                    pressed={isEditing}
                    onClick={() => setIsChanging(!isEditing)}
                />
            )}
            <HoverButton label="Add bookmark" icon="add" onClick={() => setDialog({ bookmark: null })} />
        </>
    );
    const extras = (
        <>
            <BookmarkDialog
                open={dialog !== null}
                bookmark={dialog?.bookmark ?? null}
                group={dialog?.group}
                onClose={() => setDialog(null)}
                categories={categories}
                panel={source === 'panel'}
            />
            <GroupDialog name={renaming} onClose={() => setRenaming(null)} />
            {menu && (
                <WidgetMenu
                    anchor={menu.anchor}
                    title={'bookmark' in menu ? nameOf(menu.bookmark) : menu.group}
                    entries={menuEntries()}
                    onClose={() => setMenu(null)}
                />
            )}
        </>
    );

    if (minimal) {
        return (
            <nav aria-label="Bookmarks" className="group/card relative flex h-full min-h-9 items-center gap-0.5 px-1">
                <div className="flex h-full min-w-0 flex-1 flex-wrap content-center-safe items-center gap-0.5 overflow-y-auto">
                    {groups.length === 0 && <span className="px-2 text-sm text-fg-muted">No bookmarks yet.</span>}
                    {groups.map(([category, items], index) => (
                        <div key={category} className="flex min-w-0 flex-wrap items-center gap-0.5">
                            {index > 0 && (
                                <span
                                    aria-hidden
                                    className="mx-1.5 h-4 w-px bg-line-strong"
                                    onContextMenu={opens({ group: category })}
                                />
                            )}
                            {separators ? (
                                <span className="sr-only">{category}</span>
                            ) : (
                                groupName(category, 'shrink-0 px-1.5 text-xs text-fg-muted pointer-coarse:min-w-11')
                            )}
                            {items.map((bookmark) => (
                                <BookmarkLink
                                    key={bookmark.uuid}
                                    bookmark={bookmark}
                                    onContextMenu={opens({ bookmark })}
                                    onEdit={onEdit(bookmark)}
                                    className={cn(
                                        'inline-flex h-7.5 max-w-56 items-center gap-1.5 rounded-lg text-sm text-fg-muted hover:bg-hover hover:text-fg pointer-coarse:h-11 pointer-coarse:min-w-11',
                                        bookmark.title ? 'px-2' : 'w-7.5 justify-center',
                                    )}
                                >
                                    <Favicon bookmark={bookmark} small />
                                    {bookmark.title && <span className="truncate">{bookmark.title}</span>}
                                </BookmarkLink>
                            ))}
                        </div>
                    ))}
                </div>
                {/* Under the bar, where it takes no room from the bookmarks. */}
                {hint(
                    'popover pointer-events-none absolute top-full right-0 z-10 mt-1 rounded-full px-3 py-1 max-md:top-auto max-md:bottom-full max-md:mb-1',
                )}
                {/* Outside the part that wraps and scrolls, so what was switched on can be switched off. */}
                {add && <span className="flex shrink-0 gap-0.5 max-md:self-start">{add}</span>}
                {extras}
            </nav>
        );
    }

    return (
        <section className="group/card flex h-full min-h-0 flex-col">
            <WidgetHeading title="Bookmarks">{add}</WidgetHeading>
            {hint('pb-1')}
            <div className="min-h-0 flex-1 overflow-y-auto scroll-tail">
                {groups.length === 0 && (
                    <p className="px-1 py-2 text-sm text-fg-muted">
                        {source === 'panel'
                            ? 'No panel pages bookmarked yet.'
                            : 'No bookmarks yet. Add the sites you open every day.'}
                    </p>
                )}
                {groups.map(([category, items], index) => (
                    <div key={category}>
                        {!separators ? (
                            <Caption className="px-2 pt-3 pb-1">
                                {groupName(category, '-mx-2 -my-1 max-w-[calc(100%+1rem)] px-2')}
                            </Caption>
                        ) : index > 0 ? (
                            <hr
                                aria-label={category}
                                className="mx-2 my-2 border-line"
                                onContextMenu={opens({ group: category })}
                            />
                        ) : null}
                        <div className="grid grid-cols-[repeat(auto-fill,minmax(12rem,1fr))] gap-x-2 gap-y-0.5">
                            {items.map((bookmark) => (
                                <BookmarkLink
                                    key={bookmark.uuid}
                                    bookmark={bookmark}
                                    onContextMenu={opens({ bookmark })}
                                    onEdit={onEdit(bookmark)}
                                    className="flex min-h-11 min-w-0 items-center gap-2.5 rounded-lg px-2 py-1.5 hover:bg-hover"
                                >
                                    <Favicon bookmark={bookmark} />
                                    <span className="min-w-0">
                                        <b className="block truncate text-sm font-medium">{nameOf(bookmark)}</b>
                                        {bookmark.title && (
                                            <small className="block truncate font-code text-xs text-fg-muted">
                                                {shortUrl(bookmark.url)}
                                            </small>
                                        )}
                                    </span>
                                </BookmarkLink>
                            ))}
                        </div>
                    </div>
                ))}
            </div>
            {extras}
        </section>
    );
}

/** Draws a picked image into a small square PNG, so any upload stays a few KB. */
function shrinkIcon(file: File): Promise<string> {
    return new Promise((resolve, reject) => {
        const url = URL.createObjectURL(file);
        const image = new Image();
        image.onload = () => {
            const canvas = document.createElement('canvas');
            canvas.width = canvas.height = 64;
            const scale = Math.min(64 / image.naturalWidth, 64 / image.naturalHeight);
            const w = image.naturalWidth * scale;
            const h = image.naturalHeight * scale;
            canvas.getContext('2d')?.drawImage(image, (64 - w) / 2, (64 - h) / 2, w, h);
            URL.revokeObjectURL(url);
            resolve(canvas.toDataURL('image/png'));
        };
        image.onerror = () => {
            URL.revokeObjectURL(url);
            reject(new Error('unreadable'));
        };
        image.src = url;
    });
}

function BookmarkDialog({
    open,
    bookmark,
    group,
    onClose,
    categories,
    panel,
}: {
    open: boolean;
    /** The bookmark to edit, or null for a new one. */
    bookmark: Bookmark | null;
    /** The group a new bookmark starts in. */
    group?: string;
    onClose: () => void;
    categories: string[];
    panel: boolean;
}) {
    const groups = categories.length > 0 ? categories : ['General'];
    const blank = { url: panel ? '/' : '', title: '', category: groups[0], icon: null as string | null };
    const form = useForm(blank);
    const [newGroup, setNewGroup] = useState(false);
    const [touchedTitle, setTouchedTitle] = useState(false);
    const [iconError, setIconError] = useState<string | null>(null);
    const picker = useRef<HTMLInputElement>(null);

    useEffect(() => {
        if (open) {
            form.setData(
                bookmark
                    ? { url: bookmark.url, title: bookmark.title, category: bookmark.category, icon: bookmark.icon }
                    : { ...blank, category: group ?? blank.category },
            );
            form.clearErrors();
            setNewGroup(false);
            setTouchedTitle(bookmark !== null);
            setIconError(null);
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [open]);

    const { apps } = usePage<SharedProps>().props;
    const [suggesting, setSuggesting] = useState(false);
    const urlId = useId();
    // Panel pages and apps for an address that starts with /, like the search bar's results: five at most.
    const typed = form.data.url.trim().toLowerCase();
    const suggestions =
        suggesting && typed.startsWith('/')
            ? [
                  ...pages,
                  ...apps.map((app) => ({ title: app.name, href: `/apps/${app.key}`, icon: 'apps' as IconName })),
              ]
                  .filter(
                      (page) =>
                          page.href !== typed &&
                          (page.href.startsWith(typed) || page.title.toLowerCase().includes(typed.slice(1))),
                  )
                  .slice(0, 5)
            : [];

    const setUrl = (url: string) =>
        form.setData((data) => ({ ...data, url, title: touchedTitle ? data.title : guessTitle(url) }));
    const pick = (href: string) => {
        setUrl(href);
        setSuggesting(false);
    };
    const parts = useOptions({
        count: suggestions.length,
        onPick: (index) => pick(suggestions[index].href),
        initial: 0,
    });

    const guessTitle = (url: string) => {
        if (isPanelLink(url)) {
            return apps.find((app) => url === `/apps/${app.key}`)?.name ?? pageFor(url)?.title ?? '';
        }
        try {
            const host = new URL(url).hostname.replace(/^www\./, '');
            return host.charAt(0).toUpperCase() + host.slice(1);
        } catch {
            return '';
        }
    };

    const pickIcon = async (file: File | undefined) => {
        if (!file) {
            return;
        }
        try {
            form.setData('icon', await shrinkIcon(file));
            setIconError(null);
        } catch {
            setIconError('That file isn’t an image this browser can read.');
        }
    };

    return (
        <Dialog open={open} onClose={onClose} title={bookmark ? 'Edit bookmark' : 'New bookmark'}>
            <p className="-mt-2 text-sm text-fg-muted">
                A website starts with https://. A panel page starts with /: type / to pick one, or paste the path from
                the address bar, like /projects/….
            </p>
            <form
                className="space-y-4"
                onSubmit={(event) => {
                    event.preventDefault();
                    const options = { preserveScroll: true, onSuccess: onClose };
                    if (bookmark) {
                        form.put(`/bookmarks/${bookmark.uuid}`, options);
                    } else {
                        form.post('/bookmarks', options);
                    }
                }}
            >
                <div className="relative space-y-1.5">
                    <label htmlFor={urlId} className="block text-sm font-medium">
                        URL
                    </label>
                    <input
                        {...parts.inputProps}
                        id={urlId}
                        className="input font-code"
                        placeholder="https://example.com  or  /projects for a panel page"
                        value={form.data.url}
                        aria-invalid={!!form.errors.url}
                        maxLength={2000}
                        onFocus={() => setSuggesting(true)}
                        onBlur={() => setSuggesting(false)}
                        onChange={(event) => {
                            setUrl(event.target.value);
                            setSuggesting(true);
                            parts.setActive(0);
                        }}
                        onKeyDown={(event) => {
                            parts.inputProps.onKeyDown(event);
                            if (suggestions.length === 0) return;
                            if (event.key === 'Tab' && !event.shiftKey) {
                                event.preventDefault();
                                pick(suggestions[parts.active].href);
                            } else if (event.key === 'Escape') {
                                event.preventDefault();
                                event.stopPropagation();
                                setSuggesting(false);
                            }
                        }}
                    />
                    {suggestions.length > 0 && (
                        <OptionList
                            className="popover absolute inset-x-0 top-full z-30 mt-1.5 rounded-xl p-1.5"
                            label="Panel pages"
                            parts={parts}
                            options={suggestions.map((page) => ({
                                key: page.href,
                                content: (
                                    <>
                                        <span className="flex size-7 shrink-0 items-center justify-center rounded-lg border border-line bg-surface-2">
                                            <Icon name={page.icon} size={14} />
                                        </span>
                                        <span className="min-w-0 flex-1 truncate font-medium">{page.title}</span>
                                        <span className="shrink-0 font-code text-xs text-fg-muted">{page.href}</span>
                                    </>
                                ),
                            }))}
                        />
                    )}
                    {form.errors.url && (
                        <span className="error">Use a full address (https://…) or a path that starts with /.</span>
                    )}
                </div>
                <div className="flex items-end gap-3">
                    <label className="block min-w-0 flex-1 space-y-1.5">
                        <span className="text-sm font-medium">
                            Name <span className="font-normal text-fg-muted">(optional)</span>
                        </span>
                        <input
                            className="input"
                            placeholder="Empty shows only the icon"
                            value={form.data.title}
                            aria-invalid={!!form.errors.title}
                            maxLength={255}
                            onChange={(event) => {
                                setTouchedTitle(true);
                                form.setData('title', event.target.value);
                            }}
                        />
                    </label>
                    <div className="flex shrink-0 items-center gap-1.5">
                        <button
                            type="button"
                            title="Use your own icon"
                            aria-label="Use your own icon"
                            onClick={() => picker.current?.click()}
                            className="flex size-10 items-center justify-center rounded-lg border border-line hover:bg-hover"
                        >
                            <Favicon bookmark={form.data} />
                        </button>
                        {form.data.icon && (
                            <Button type="button" variant="ghost" onClick={() => form.setData('icon', null)}>
                                Site icon
                            </Button>
                        )}
                        <input
                            ref={picker}
                            type="file"
                            hidden
                            accept="image/png,image/jpeg,image/webp,image/gif,image/x-icon,.ico"
                            onChange={(event) => {
                                void pickIcon(event.target.files?.[0]);
                                event.target.value = '';
                            }}
                        />
                    </div>
                </div>
                {form.errors.title && <span className="error">{form.errors.title}</span>}
                {(iconError || form.errors.icon) && (
                    <span className="error">{iconError ?? 'Pick a PNG, JPEG, WebP, GIF or ICO image.'}</span>
                )}
                <div className="space-y-1.5">
                    <span id="bookmark-group" className="text-sm font-medium">
                        Group
                    </span>
                    <div role="radiogroup" aria-labelledby="bookmark-group" className="flex flex-wrap gap-1.5">
                        {groups.map((name) => (
                            <button
                                key={name}
                                type="button"
                                role="radio"
                                aria-checked={!newGroup && form.data.category === name}
                                onClick={() => {
                                    setNewGroup(false);
                                    form.setData('category', name);
                                }}
                                className="h-7 rounded-full border border-line bg-surface px-3 pointer-coarse:h-11 pointer-coarse:px-4 text-sm text-fg-muted hover:bg-hover hover:text-fg aria-checked:border-transparent aria-checked:bg-inverse aria-checked:text-inverse-fg"
                            >
                                {name}
                            </button>
                        ))}
                        <button
                            type="button"
                            role="radio"
                            aria-checked={newGroup}
                            onClick={() => {
                                setNewGroup(true);
                                form.setData('category', '');
                            }}
                            className="h-7 rounded-full border border-dashed border-line-strong px-3 pointer-coarse:h-11 pointer-coarse:px-4 text-sm text-fg-muted hover:bg-hover hover:text-fg aria-checked:border-solid aria-checked:text-fg"
                        >
                            New group
                        </button>
                    </div>
                    {newGroup && (
                        <input
                            className="input"
                            aria-label="New group name"
                            placeholder="Group name"
                            maxLength={60}
                            autoFocus
                            value={form.data.category}
                            onChange={(event) => form.setData('category', event.target.value)}
                        />
                    )}
                </div>
                <div className="flex justify-end gap-2 pt-1">
                    <Button type="button" variant="ghost" onClick={onClose}>
                        Cancel
                    </Button>
                    <Button disabled={form.processing}>{bookmark ? 'Save changes' : 'Save bookmark'}</Button>
                </div>
            </form>
        </Dialog>
    );
}

function GroupDialog({ name, onClose }: { name: string | null; onClose: () => void }) {
    const form = useForm({ name: '', to: '' });

    useEffect(() => {
        if (name !== null) {
            form.setData({ name, to: name });
            form.clearErrors();
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [name]);

    return (
        <Dialog open={name !== null} onClose={onClose} title="Rename group">
            <form
                className="space-y-4"
                onSubmit={(event) => {
                    event.preventDefault();
                    form.put('/bookmark-groups', { preserveScroll: true, onSuccess: onClose });
                }}
            >
                <label className="block space-y-1.5">
                    <span className="text-sm font-medium">Name</span>
                    <input
                        className="input"
                        data-autofocus
                        maxLength={60}
                        value={form.data.to}
                        aria-invalid={!!form.errors.to}
                        onChange={(event) => form.setData('to', event.target.value)}
                    />
                    {form.errors.to && <span className="error">{form.errors.to}</span>}
                    <span className="block text-xs text-fg-muted">A name another group has merges the two.</span>
                </label>
                <div className="flex justify-end gap-2 pt-1">
                    <Button type="button" variant="ghost" onClick={onClose}>
                        Cancel
                    </Button>
                    <Button disabled={form.processing || form.data.to.trim() === ''}>Rename</Button>
                </div>
            </form>
        </Dialog>
    );
}

// ---------------------------------------------------------------- Stat cards

/**
 * A widget hidden while locked: its frame and title stay, its content is a redaction with a way
 * to unlock. The page never had the content, so there is nothing to blur.
 */
export function HiddenWidget({ title, caption, bar }: { title: string; caption: boolean; bar: boolean }) {
    const unlock = (
        <button
            type="button"
            aria-haspopup="dialog"
            className="text-accent-ink hover:underline"
            onClick={(event) => requestUnlock(undefined, event.currentTarget)}
        >
            Unlock
        </button>
    );

    if (bar) {
        return (
            <p className="flex items-center gap-2 px-2 py-2 text-sm text-fg-muted">
                <Icon name="lock" size={14} className="shrink-0 text-privilege-ink" />
                <span className="truncate">{title} hidden while locked.</span> {unlock}
            </p>
        );
    }

    const body = (
        <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-2 overflow-hidden text-center">
            <div aria-hidden className="flex w-full max-w-40 flex-col items-center gap-1.5 max-[30rem]:hidden">
                <span className="h-1.5 w-full rounded-full bg-surface-2" />
                <span className="h-1.5 w-3/4 rounded-full bg-surface-2" />
            </div>
            <p className="flex flex-wrap items-center justify-center gap-x-1.5 text-sm text-fg-muted">
                <Icon name="lock" size={13} className="text-privilege-ink" />
                Hidden while locked. {unlock}
            </p>
        </div>
    );

    return caption ? (
        <StatCard caption={title}>{body}</StatCard>
    ) : (
        <section className="flex h-full min-h-0 flex-col gap-2">
            <WidgetHeading title={title} />
            {body}
        </section>
    );
}

/**
 * A card of a few lines. Where it is too low for them they first move together, then whole lines go, by
 * their `data-drop`, the lowest first: never a part of one. What went is told on hover.
 */
function StatCard({ caption, children }: { caption: string; children: ReactNode }) {
    const shown = useContext(TitleShown);
    const card = useRef<HTMLDivElement>(null);

    const fit = () => {
        const element = card.current;
        if (!element) return;
        const isTooLow = () => element.scrollHeight > element.clientHeight + 1;
        const lines = [...element.querySelectorAll<HTMLElement>('[data-drop]')].sort(
            (a, b) => Number(a.dataset.drop) - Number(b.dataset.drop),
        );
        lines.forEach((line) => (line.hidden = false));
        element.toggleAttribute('data-tight', false);
        element.toggleAttribute('data-tight', isTooLow());
        const dropped: string[] = [];
        for (const line of lines) {
            if (!isTooLow()) break;
            dropped.push(line.dataset.told ?? line.innerText);
            line.hidden = true;
        }
        element.title = dropped.join('\n');
    };
    const latest = useRef(fit);
    latest.current = fit;

    // After every render: a line that says something else may need more room than it did.
    useLayoutEffect(fit);
    useEffect(() => {
        const observer = new ResizeObserver(() => latest.current());
        if (card.current) observer.observe(card.current);
        void document.fonts?.ready.then(() => latest.current());
        return () => observer.disconnect();
    }, []);

    return (
        <div
            ref={card}
            className="group/stat flex h-full min-h-0 flex-col gap-2 overflow-hidden data-tight:gap-1 *:data-drop:shrink-0"
        >
            {/* The same distance to the first line in every card of a row. */}
            {shown ? (
                <Caption className="group-data-tight/stat:mb-1">{caption}</Caption>
            ) : (
                <h2 className="sr-only">{caption}</h2>
            )}
            {children}
        </div>
    );
}

const big = 'text-[1.75rem]/[1.1] font-semibold tracking-tight tabular-nums';

/** A thin split bar; colours carry meaning only together with the words under it. */
function Split({ parts, label }: { parts: { value: number; className: string }[]; label: string }) {
    const total = parts.reduce((sum, part) => sum + part.value, 0);
    return (
        <div role="img" aria-label={label} className="flex h-1.5 shrink-0 gap-0.75">
            {total === 0 ? (
                <span className="flex-1 rounded-full bg-surface-2" />
            ) : (
                parts
                    .filter((part) => part.value > 0)
                    .map((part, index) => (
                        <span key={index} className={cn('rounded-full', part.className)} style={{ flex: part.value }} />
                    ))
            )}
        </div>
    );
}

export function ProjectsWidget({ overview }: { overview: Overview }) {
    const locked = !useUnlocked();
    const services = overview.services ?? 0;
    return (
        <StatCard caption="Projects">
            <div className="tap-links flex">
                <Link
                    href="/projects"
                    onClick={(event) => unlockFirst(event, locked)}
                    className={cn(big, 'hover:text-accent-ink')}
                >
                    {overview.projects ?? 0}
                </Link>
            </div>
            <div data-drop={2} className="mt-auto text-sm text-fg-muted">
                {services} {services === 1 ? 'service' : 'services'}
                <span data-drop={1} data-told={`${services} services in them`}>
                    {' '}
                    in them
                </span>
            </div>
        </StatCard>
    );
}

export function ServiceCountsWidget({ overview }: { overview: Overview }) {
    const { services = 0, fromGit = 0, databases = 0 } = overview;
    const compose = services - fromGit;
    const sources = `${fromGit} Git · ${compose} Compose`;
    const inDatabases = `${databases} ${databases === 1 ? 'database' : 'databases'}`;

    return (
        <StatCard caption="Services">
            <div className={big}>{services}</div>
            <Split
                label={sources}
                parts={[
                    { value: fromGit, className: 'bg-fg' },
                    { value: compose, className: 'bg-fg-subtle' },
                ]}
            />
            <div data-drop={2} className="mt-auto text-sm text-fg-muted">
                {sources}
                <span data-drop={1} data-told={inDatabases}>
                    {' '}
                    · {inDatabases}
                </span>
            </div>
        </StatCard>
    );
}

export function DeploysWidget({ overview }: { overview: Overview }) {
    const days = overview.deploysPerDay ?? Array<number>(14).fill(0);
    const last = days.slice(7).reduce((a, b) => a + b, 0);
    const before = days.slice(0, 7).reduce((a, b) => a + b, 0);
    const change = before === 0 ? null : Math.round(((last - before) / before) * 100);
    const peak = Math.max(1, ...days);
    const tone: Tone = change === null || change === 0 ? 'neutral' : change > 0 ? 'success' : 'danger';

    return (
        <StatCard caption="Deploys / 7d">
            <div className="flex items-end justify-between gap-3">
                <div className={cn(big, 'shrink-0')}>{last}</div>
                <div
                    role="img"
                    aria-label={`Deploys per day, last 14 days: ${days.join(', ')}`}
                    // Narrower where there is less room: the newest days stand last and must not be cut off.
                    className="flex h-7.5 max-w-27.5 min-w-0 flex-1 items-end gap-[2.75%]"
                >
                    {days.map((count, index) => (
                        <span
                            key={index}
                            className={cn('min-w-0 flex-1 rounded-xs', count > 0 ? 'bg-fg' : 'bg-surface-2')}
                            style={{ height: `${4 + (count / peak) * 26}px` }}
                        />
                    ))}
                </div>
            </div>
            <div data-drop={2} className="mt-auto flex items-center gap-2 text-sm text-fg-muted">
                {change === null ? (
                    <span>{before === 0 && last === 0 ? 'No deploys in two weeks' : 'None the week before'}</span>
                ) : (
                    <>
                        <Badge tone={tone}>
                            {change > 0 ? '+' : change < 0 ? '−' : ''}
                            {Math.abs(change)}%
                        </Badge>
                        <span data-drop={1}>vs the week before</span>
                    </>
                )}
            </div>
        </StatCard>
    );
}

const bars: Record<Tone, string> = {
    success: 'bg-success',
    info: 'bg-info',
    warning: 'bg-warning',
    danger: 'bg-danger',
    neutral: 'bg-fg-subtle',
    accent: 'bg-accent',
};

/** The hub's services by status, in the words and the order of a project's card. */
export function StatusWidget({ overview }: { overview: Overview }) {
    const counts = summarise((overview.statuses ?? []).map((status) => ({ status })));

    return (
        <StatCard caption="Status">
            <Split
                label={counts.map(({ count, label }) => `${count} ${label}`).join(', ') || 'No services'}
                parts={counts.map(({ status, count }) => ({ value: count, className: bars[stateOf(status).tone] }))}
            />
            {counts.length === 0 ? (
                <p className="text-sm text-fg-muted">No services yet</p>
            ) : (
                <FitRow
                    items={counts}
                    rows="fill"
                    keyOf={({ status }) => status}
                    render={(count) => <CountOf {...count} />}
                    label="statuses"
                    className="gap-x-3 gap-y-0.5 text-sm text-fg-muted"
                />
            )}
        </StatCard>
    );
}

/** The old all-in-one numbers card, kept for layouts saved before the four stat cards. */
export function OverviewWidget({ overview }: { overview: Overview }) {
    const locked = !useUnlocked();
    const { projects = 0, services = 0, running = 0, statuses = [] } = overview;
    const troubled = summarise(statuses.filter(isInTrouble).map((status) => ({ status })));
    const troubles = troubled.reduce((sum, { count }) => sum + count, 0);
    const worst = stateOf(troubled[0]?.status ?? 'needs-attention');
    const tiles = [
        { label: 'Projects', value: projects, href: '/projects', tone: '' },
        { label: 'Services', value: services, href: '/projects', tone: '' },
        {
            label: 'Healthy',
            value: running,
            href: '/containers',
            tone: running > 0 ? 'text-success' : '',
            state: stateOf('running'),
        },
        {
            label: troubles === 1 ? 'Needs attention' : 'Need attention',
            value: troubles,
            href: '/projects',
            tone: troubles === 0 ? '' : worst.tone === 'danger' ? 'text-danger' : 'text-warning',
            state: worst,
            title: troubled.map(({ count, label }) => `${count} ${label}`).join(', '),
        },
    ];

    return (
        <div className="-mx-2 grid grid-cols-2 sm:grid-cols-4">
            {tiles.map((tile) => (
                <Link
                    key={tile.label}
                    href={tile.href}
                    title={tile.title || undefined}
                    onClick={(event) => unlockFirst(event, locked)}
                    className="rounded-md px-2 py-2 hover:bg-hover"
                >
                    <span className={`block text-2xl font-semibold tabular-nums ${tile.tone}`}>{tile.value}</span>
                    <span className="flex items-center gap-1.5 text-xs text-fg-muted">
                        {tile.state && <StatusIcon state={tile.state} />}
                        {tile.label}
                    </span>
                </Link>
            ))}
        </div>
    );
}

/** A name with its look on one line; a row that wrapped would push another out of the widget. */
function ShortName({ named, fallback }: { named: { name: string } & Look; fallback: IconName }) {
    return (
        <span className="flex min-w-0 items-center gap-1.5" title={named.name}>
            <EntityIcon icon={named.icon} color={named.color} fallback={fallback} />
            <span className={cn('truncate', named.color && colorClass[named.color])}>{named.name}</span>
        </span>
    );
}

/**
 * What a deployment still needs a look for. One that a later good one of its service made up for is
 * history. They come newest first.
 */
export const troublesOf = (deployments: RecentDeployment[]) =>
    deployments.map(({ status, action, service }, index) => {
        const isMadeUpFor = deployments
            .slice(0, index)
            .some(
                (later) =>
                    later.service.uuid === service.uuid && later.action === action && later.status === 'succeeded',
            );
        return isAlarming(status, 'job') && !isMadeUpFor ? status : null;
    });

export function DeploymentsWidget({ deployments }: { deployments: RecentDeployment[] }) {
    const titled = useContext(TitleShown);
    const locked = !useUnlocked();
    return (
        <section className="@container flex h-full min-h-0 flex-col">
            <WidgetHeading title="Recent deployments" />
            {deployments.length === 0 ? (
                <p className="text-sm text-fg-muted">Nothing deployed yet.</p>
            ) : (
                <WholeRows
                    href="/deployments"
                    troubles={troublesOf(deployments)}
                    className={cn('-mx-4 -mb-4', !titled && '-mt-4 [&_th]:border-t-0')}
                    moreClassName="border-t border-line px-4"
                >
                    <table aria-label="Recent deployments" className="w-full text-sm">
                        <thead>
                            <tr className="text-left text-xs text-fg-muted">
                                <th scope="col" className="border-t border-line px-4 py-2 font-medium">
                                    Service
                                </th>
                                <th scope="col" className="border-t border-line px-4 py-2 font-medium">
                                    Status
                                </th>
                                <th scope="col" className="border-t border-line px-4 py-2 font-medium @max-md:hidden">
                                    Deployed
                                </th>
                            </tr>
                        </thead>
                        <tbody>
                            {deployments.map((deployment) => (
                                <tr key={deployment.id} data-whole-row>
                                    <td className="w-full max-w-0 border-t border-line px-4 py-2.5 tap-links">
                                        <Link
                                            href={`/services/${deployment.service.uuid}?tab=deployments`}
                                            onClick={(event) => unlockFirst(event, locked)}
                                            className="block font-medium hover:underline"
                                        >
                                            <ShortName named={deployment.service} fallback="services" />
                                        </Link>
                                        <span className="block truncate text-xs text-fg-muted">
                                            {[deployment.service.project, statusLabel(deployment.action)]
                                                .filter(Boolean)
                                                .join(' · ')}
                                        </span>
                                    </td>
                                    <td className="border-t border-line px-4 py-2.5 whitespace-nowrap">
                                        <Status value={deployment.status} kind="job" />
                                        {/* Beside it the date would leave the names a few letters. */}
                                        <Time
                                            value={deployment.created_at}
                                            className="block text-xs text-fg-muted @md:hidden"
                                        />
                                    </td>
                                    <td className="border-t border-line px-4 py-2.5 whitespace-nowrap text-fg-muted @max-md:hidden">
                                        <Time value={deployment.created_at} />
                                    </td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                </WholeRows>
            )}
        </section>
    );
}

// ---------------------------------------------------------------- Everything else

export type GreetingMode = 'time' | 'custom' | 'off';
export type ClockHours = 'auto' | '12' | '24';

/** What a custom greeting may name, written as `{first_name}`. */
export const greetingFields = ['full_name', 'first_name', 'last_name', 'email'] as const;

/** Fills a greeting's placeholders. A one-word name has no last name, so that part just drops out. */
export function fillGreeting(line: string, user: { name: string; email: string } | null): string {
    const [first = '', ...rest] = (user?.name ?? '').trim().split(/\s+/);
    const values: Record<(typeof greetingFields)[number], string> = {
        full_name: user?.name.trim() ?? '',
        first_name: first,
        last_name: rest.join(' '),
        email: user?.email ?? '',
    };
    return line
        .replace(/\{(full_name|first_name|last_name|email)\}/g, (_, field: keyof typeof values) => values[field])
        .replace(/\s+([,.!?])/g, '$1')
        .replace(/\s{2,}/g, ' ')
        .trim();
}

export function ClockWidget({
    greeting: mode,
    greetings,
    hours,
    seconds,
    date,
}: {
    greeting: GreetingMode;
    /** The person's own greetings, one per line; one is picked each time the page loads. */
    greetings: string;
    hours: ClockHours;
    seconds: boolean;
    date: boolean;
}) {
    const { auth } = usePage<SharedProps>().props;
    const [now, setNow] = useState(() => new Date());
    // Drawn once, so the greeting doesn't change with every tick of the clock.
    const [pick] = useState(() => Math.random());

    useEffect(() => {
        const timer = window.setInterval(() => setNow(new Date()), 1000);
        return () => window.clearInterval(timer);
    }, []);

    const hour = now.getHours();
    const byTime = `${hour < 5 ? 'Good night' : hour < 12 ? 'Good morning' : hour < 18 ? 'Good afternoon' : 'Good evening'}${auth ? `, ${auth.name}` : ''}`;
    const own = greetings
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean);
    const custom = own.length > 0 ? fillGreeting(own[Math.floor(pick * own.length)], auth) : '';
    const greeting = mode === 'off' ? null : mode === 'custom' && custom ? custom : byTime;
    const time = now.toLocaleTimeString(undefined, {
        hour: '2-digit',
        minute: '2-digit',
        second: seconds ? '2-digit' : undefined,
        hour12: hours === 'auto' ? undefined : hours === '12',
    });

    return (
        <StatCard caption="Clock">
            <div className="@container">
                <div
                    className="leading-[1.1] font-semibold tracking-tight whitespace-nowrap tabular-nums"
                    // As large as the card's width lets the whole time fit on one line.
                    style={{ fontSize: `min(2.25rem, ${(100 / (time.length * 0.62)).toFixed(1)}cqw)` }}
                >
                    {time}
                </div>
            </div>
            {date && (
                <div data-drop={2} className="truncate text-sm text-fg-muted">
                    {now.toLocaleDateString('en-GB', { weekday: 'long', day: 'numeric', month: 'long' })}
                </div>
            )}
            {greeting && (
                <div data-drop={1} className="truncate text-sm text-fg-muted" title={greeting}>
                    {greeting}
                </div>
            )}
        </StatCard>
    );
}

export function ServicesWidget({ services, error }: { services: Service[]; error: string | null }) {
    const groups = useMemo(() => groupBy(services, (s) => s.group), [services]);

    return (
        <section className="flex h-full min-h-0 flex-col">
            <WidgetHeading title="Service links" />
            <div className="min-h-0 flex-1 space-y-3 overflow-y-auto">
                {groups.length === 0 && (
                    <p className="text-sm text-fg-muted">
                        {error ? `Local Podman: ${error}` : 'Deployed services with a web address show up here.'}
                    </p>
                )}
                {groups.map(([group, items]) => (
                    <div key={group} className="space-y-1">
                        <Caption className="px-1">{group}</Caption>
                        <div className="grid grid-cols-[repeat(auto-fill,minmax(10rem,1fr))] gap-x-2 gap-y-0.5">
                            {items.map((service) => (
                                <a
                                    key={service.url}
                                    href={service.url}
                                    title={`${service.name}\n${service.url}`}
                                    className="flex min-h-11 min-w-0 items-center gap-2.5 rounded-lg px-2 text-sm font-medium hover:bg-hover"
                                >
                                    <EntityIcon icon={service.icon} fallback={service.logo ?? 'containers'} size={20} />
                                    <span className="min-w-0">
                                        <span className="block truncate">{service.name}</span>
                                        <span className="block text-xs font-normal text-fg-muted">
                                            <Status value={service.status} />
                                        </span>
                                    </span>
                                </a>
                            ))}
                        </div>
                    </div>
                ))}
            </div>
        </section>
    );
}

function Meter({ label, used, total, drop }: { label: string; used: number; total: number; drop: number }) {
    const percent = total > 0 ? Math.round((used / total) * 100) : 0;

    return (
        <div data-drop={drop} data-told={`${label}: ${percent}%`}>
            <div className="flex flex-wrap justify-between gap-x-2 text-xs whitespace-nowrap text-fg-muted">
                <span>{label}</span>
                <span className="tabular-nums">
                    {gib(used)} / {gib(total)} GiB
                </span>
            </div>
            <div className="mt-1 h-1.5 overflow-hidden rounded-full bg-surface-2" title={`${percent}%`}>
                <div
                    className={`h-1.5 rounded-full transition-[width] duration-[var(--motion-slow)] ${percent > 85 ? 'bg-danger' : 'bg-success'}`}
                    style={{ width: `${percent}%` }}
                />
            </div>
        </div>
    );
}

export function MachineWidget({ host }: { host: HostStats }) {
    const about = `${host.hostname} · ${host.cpus} CPUs · up ${uptime(host.uptime_secs)}`;
    return (
        <StatCard caption="This machine">
            <div data-drop={1} className="truncate text-xs text-fg-muted" title={about}>
                {about}
            </div>
            <div data-drop={2} data-told={`Load: ${host.load.map((value) => value.toFixed(2)).join(', ')}`}>
                <div className="@container">
                    {/* In a narrow card the numbers are smaller and the first one says "load" for all three. */}
                    <div className="grid grid-cols-3 gap-2 text-center">
                        {host.load.map((value, index) => (
                            <div key={index}>
                                <div className="text-sm/7 font-semibold tabular-nums @[12rem]:text-lg/7">
                                    {value.toFixed(2)}
                                </div>
                                <div className="text-xs whitespace-nowrap text-fg-muted">
                                    <span className={cn(index > 0 && 'hidden @[12rem]:inline')}>load </span>
                                    {[1, 5, 15][index]}m
                                </div>
                            </div>
                        ))}
                    </div>
                </div>
            </div>
            <Meter
                label="Memory"
                used={host.memory_total_bytes - host.memory_available_bytes}
                total={host.memory_total_bytes}
                drop={3}
            />
            <Meter
                label="Disk /"
                used={host.disk_total_bytes - host.disk_available_bytes}
                total={host.disk_total_bytes}
                drop={4}
            />
        </StatCard>
    );
}

export type ServerSort = 'name' | 'recent' | 'oldest' | 'custom';

/** Rows in the chosen order. With the person's own order, servers it doesn't name come last, oldest first. */
export function sortServers(servers: ServerRow[], sort: ServerSort, order: string[]): ServerRow[] {
    const byAge = (a: ServerRow, b: ServerRow) =>
        a.createdAt.localeCompare(b.createdAt) || a.uuid.localeCompare(b.uuid);
    const rows = [...servers];
    switch (sort) {
        case 'name':
            return rows.sort((a, b) => a.name.localeCompare(b.name));
        case 'oldest':
            return rows.sort(byAge);
        case 'recent':
            return rows.sort((a, b) => byAge(b, a));
        case 'custom': {
            const place = (server: ServerRow) => {
                const index = order.indexOf(server.uuid);
                return index === -1 ? order.length : index;
            };
            return rows.sort((a, b) => place(a) - place(b) || byAge(a, b));
        }
    }
}

/** What a server needs a look for: how it is, or a disk that is nearly full. */
export const troubleOf = ({ status, disk }: ServerRow) =>
    isAlarming(status, 'server') ? status : disk !== null && disk >= DISK_FULL ? 'needs-attention' : null;

export function ServersWidget({
    servers: unsorted,
    sort,
    order,
    addresses,
}: {
    servers: ServerRow[];
    sort: ServerSort;
    order: string[];
    addresses: boolean;
}) {
    const servers = useMemo(() => sortServers(unsorted, sort, order), [unsorted, sort, order]);
    return (
        <section className="flex h-full min-h-0 flex-col">
            <WidgetHeading title="Servers" />
            {servers.length === 0 ? (
                <p className="text-sm text-fg-muted">No remote servers yet. Add them under Servers.</p>
            ) : (
                <WholeRows href="/servers" troubles={servers.map(troubleOf)}>
                    <ul className="@container divide-y divide-line">
                        {servers.map((server) => (
                            <li
                                key={server.uuid}
                                data-whole-row
                                className="flex min-w-0 items-center gap-3 py-2 text-sm [&[hidden]]:hidden"
                            >
                                <span className="min-w-0 font-medium">
                                    <ShortName named={server} fallback="servers" />
                                </span>
                                {addresses && server.host && (
                                    <span
                                        // Only where it leaves the name its room.
                                        className="hidden truncate font-code text-xs text-fg-muted @sm:inline"
                                        title={server.host}
                                    >
                                        {server.host}
                                    </span>
                                )}
                                {server.disk !== null && (
                                    <span
                                        className={cn(
                                            'ml-auto shrink-0 text-xs tabular-nums',
                                            server.disk >= DISK_FULL ? 'text-warning' : 'text-fg-muted',
                                        )}
                                    >
                                        Disk {server.disk}%
                                    </span>
                                )}
                                <span className={cn('shrink-0', server.disk === null && 'ml-auto')}>
                                    <Status value={server.status} kind="server" />
                                </span>
                            </li>
                        ))}
                    </ul>
                </WholeRows>
            )}
        </section>
    );
}

export function NotesWidget({ note, preview }: { note: string | null; preview: boolean }) {
    const [value, setValue] = useState(note ?? '');
    const [state, setState] = useState<'saved' | 'typing' | 'saving'>('saved');
    const timer = useRef<number>(undefined);

    const save = (text: string) => {
        setState('saving');
        router.put(
            '/home/note',
            { note: text },
            { preserveScroll: true, preserveState: true, only: ['note'], onFinish: () => setState('saved') },
        );
    };

    return (
        <section className="flex h-full min-h-0 flex-col gap-2">
            <WidgetHeading title="Notes">
                <span className="text-xs text-fg-muted" aria-live="polite">
                    {state === 'saved' ? 'Saved' : state === 'saving' ? 'Saving…' : ''}
                </span>
            </WidgetHeading>
            <textarea
                aria-label="Notes"
                value={value}
                maxLength={5000}
                disabled={preview}
                placeholder="Jot something down. It saves as you type."
                onChange={(event) => {
                    setValue(event.target.value);
                    setState('typing');
                    window.clearTimeout(timer.current);
                    const text = event.target.value;
                    timer.current = window.setTimeout(() => save(text), 800);
                }}
                className="input min-h-16 flex-1 resize-none text-sm"
            />
        </section>
    );
}

export function PanelsWidget({ panels }: { panels: Panel[] }) {
    const [adding, setAdding] = useState(false);
    const form = useForm({ title: '', url: '', height: '' });

    return (
        <section className="group/card flex h-full min-h-0 flex-col">
            <WidgetHeading title="Panels">
                <HoverButton label="Add a panel" icon="add" onClick={() => setAdding(true)} />
            </WidgetHeading>
            <div className="min-h-0 flex-1 space-y-3 overflow-y-auto">
                {panels.length === 0 && (
                    <p className="text-sm text-fg-muted">Embed a Grafana panel, or any page that allows embedding.</p>
                )}
                {panels.map((panel) => (
                    <div key={panel.uuid} className="group/row space-y-1">
                        <div className="flex items-center gap-2">
                            <h3 className="truncate text-xs text-fg-muted" title={panel.title}>
                                {panel.title}
                            </h3>
                            <a
                                href={panel.url}
                                target="_blank"
                                rel="noreferrer"
                                title={`Open ${panel.url} in a new tab`}
                                className="tap gap-1 text-xs text-fg-muted hover:text-fg"
                            >
                                <Icon name="link" size={12} />
                                <span className="sr-only">Open {panel.title} in a new tab</span>
                            </a>
                            <button
                                type="button"
                                aria-label={`Remove ${panel.title}`}
                                onClick={async () => {
                                    if (await confirm(`Remove the panel “${panel.title}”?`, { action: 'Remove' })) {
                                        router.delete(`/panels/${panel.uuid}`, { preserveScroll: true });
                                    }
                                }}
                                className="tap ml-auto text-fg-subtle opacity-0 group-hover/row:opacity-100 hover:text-danger focus-visible:opacity-100 pointer-coarse:opacity-100"
                            >
                                <Icon name="close" size={14} />
                            </button>
                        </div>
                        {/* A site that refuses embedding leaves the frame transparent, so this note shows through. */}
                        <div className="relative" style={{ height: panel.height }}>
                            <p className="absolute inset-0 flex items-center justify-center rounded-lg border border-dashed border-line p-4 text-center text-xs text-fg-muted">
                                Still empty? This site may not allow embedding. Use the link above to open it.
                            </p>
                            <iframe
                                src={panel.url}
                                title={panel.title}
                                className="relative h-full w-full rounded-lg border-0"
                                sandbox="allow-scripts allow-same-origin"
                            />
                        </div>
                    </div>
                ))}
            </div>
            <Dialog open={adding} onClose={() => setAdding(false)} title="New panel">
                <form
                    className="space-y-4"
                    onSubmit={(event) => {
                        event.preventDefault();
                        form.post('/panels', {
                            preserveScroll: true,
                            onSuccess: () => {
                                form.reset();
                                setAdding(false);
                            },
                        });
                    }}
                >
                    <label className="block space-y-1.5">
                        <span className="text-sm font-medium">Title</span>
                        <input
                            className="input"
                            value={form.data.title}
                            onChange={(e) => form.setData('title', e.target.value)}
                        />
                        {form.errors.title && <span className="error">{form.errors.title}</span>}
                    </label>
                    <label className="block space-y-1.5">
                        <span className="text-sm font-medium">Embed URL</span>
                        <input
                            className="input font-code"
                            value={form.data.url}
                            onChange={(e) => form.setData('url', e.target.value)}
                        />
                        {form.errors.url && <span className="error">{form.errors.url}</span>}
                    </label>
                    <label className="block space-y-1.5">
                        <span className="text-sm font-medium">Height in pixels</span>
                        <input
                            className="input"
                            type="number"
                            placeholder="300"
                            value={form.data.height}
                            onChange={(e) => form.setData('height', e.target.value)}
                        />
                        {form.errors.height && <span className="error">{form.errors.height}</span>}
                    </label>
                    <div className="flex justify-end gap-2 pt-1">
                        <Button type="button" variant="ghost" onClick={() => setAdding(false)}>
                            Cancel
                        </Button>
                        <Button disabled={form.processing}>Add panel</Button>
                    </div>
                </form>
            </Dialog>
        </section>
    );
}
