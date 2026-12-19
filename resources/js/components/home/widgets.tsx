import { Link, router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useId, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import { ServerStatus, statusLabel } from '@/components/StatusDot';
import Badge from '@/components/ui/Badge';
import type { Tone } from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import WidgetMenu from '@/components/home/WidgetMenu';
import type { MenuAnchor, MenuEntry } from '@/components/home/WidgetMenu';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import Time from '@/components/ui/Time';
import { confirm } from '@/lib/confirm';
import { cn } from '@/lib/utils';
import type { Service, SharedProps } from '@/types';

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

export interface ServerRow {
    uuid: string;
    name: string;
    host: string;
    status: string;
}

export interface Overview {
    projects: number;
    services: number;
    fromGit: number;
    databases: number;
    running: number;
    failed: number;
    /** Deploys on each of the last 14 days, oldest first. */
    deploysPerDay: number[];
}

export interface RecentDeployment {
    id: number;
    action: string;
    status: string;
    created_at: string;
    service: { uuid: string; name: string; project: string | null };
}

const gib = (bytes: number) => `${(bytes / 1024 ** 3).toFixed(1)} GiB`;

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

/** A widget's title row, the same in every card. */
export function WidgetHeading({ title, children }: { title: string; children?: ReactNode }) {
    return (
        <div className="flex min-h-8 shrink-0 items-center justify-between gap-2">
            <h2 className="truncate text-[15px] font-semibold">{title}</h2>
            {children && <div className="flex shrink-0 items-center gap-0.5">{children}</div>}
        </div>
    );
}

/** The small caps label stat cards and groups use. */
function Caption({ children, className }: { children: ReactNode; className?: string }) {
    return (
        <div className={cn('text-xs font-medium tracking-wider text-fg-muted uppercase', className)}>{children}</div>
    );
}

/** Quiet icon buttons that show when the card is hovered or focused, as in the design. */
function HoverButton({ label, icon, onClick }: { label: string; icon: IconName; onClick: () => void }) {
    return (
        <button
            type="button"
            aria-label={label}
            title={label}
            onClick={onClick}
            className="tap size-7.5 justify-center rounded-lg text-fg-muted opacity-0 group-focus-within/card:opacity-100 group-hover/card:opacity-100 hover:bg-hover hover:text-fg focus-visible:opacity-100 pointer-coarse:opacity-100"
        >
            <Icon name={icon} size={16} />
        </button>
    );
}

// ---------------------------------------------------------------- Search

type PanelHit = { title: string; sub: string; href: string; icon: IconName; external: boolean };

const pages: { title: string; href: string; icon: IconName }[] = [
    { title: 'Home', href: '/', icon: 'home' },
    { title: 'Projects', href: '/projects', icon: 'projects' },
    { title: 'Containers', href: '/containers', icon: 'containers' },
    { title: 'Servers', href: '/servers', icon: 'servers' },
    { title: 'Proxy', href: '/proxies', icon: 'proxy' },
    { title: 'Domains', href: '/domains', icon: 'domains' },
    { title: 'Local DNS', href: '/local-dns', icon: 'localDns' },
    { title: 'Backups', href: '/backups', icon: 'backups' },
    { title: 'S3 storage', href: '/s3', icon: 's3' },
    { title: 'Git', href: '/git', icon: 'git' },
    { title: 'AI', href: '/ai', icon: 'ai' },
    { title: 'SSO', href: '/sso', icon: 'sso' },
    { title: 'Settings', href: '/settings', icon: 'settings' },
    { title: 'Appearance', href: '/appearance', icon: 'grid' },
];

/** The hub page a path belongs to, for its icon. */
function pageFor(path: string) {
    return pages.find((page) => page.href !== '/' && path.startsWith(page.href));
}

const questionWords = /^(how|what|why|when|where|who|which|can|is|are|does|do)\b/i;

export type SearchScope = 'both' | 'panel' | 'web';
export type Engine = 'google' | 'duckduckgo' | 'bing' | 'brave' | 'startpage';
export type ImageEngine = 'google' | 'duckduckgo' | 'bing' | 'brave' | 'yandex';

/** Twin of the engine names HomeWidget accepts in src/models/home_widget.rs. */
export const engines: Record<Engine, { label: string; url: string }> = {
    google: { label: 'Google', url: 'https://www.google.com/search?q={query}' },
    duckduckgo: { label: 'DuckDuckGo', url: 'https://duckduckgo.com/?q={query}' },
    bing: { label: 'Bing', url: 'https://www.bing.com/search?q={query}' },
    brave: { label: 'Brave Search', url: 'https://search.brave.com/search?q={query}' },
    startpage: { label: 'Startpage', url: 'https://www.startpage.com/sp/search?query={query}' },
};

/**
 * How each engine takes an image straight from the browser, posted as a normal form so the hub never
 * holds or forwards the file. DuckDuckGo and Brave have no upload search.
 */
const imageUploads: Partial<Record<ImageEngine, { action: string; field: string; base64?: boolean }>> = {
    google: { action: 'https://lens.google.com/v3/upload', field: 'encoded_image' },
    bing: {
        action: 'https://www.bing.com/images/search?view=detailv2&iss=sbiupload&FORM=SBIIDP',
        field: 'imageBin',
        base64: true,
    },
    yandex: { action: 'https://yandex.com/images/search?rpt=imageview', field: 'upfile' },
};

function postImage(file: File, engine: ImageEngine) {
    const upload = imageUploads[engine];
    if (!upload) {
        return;
    }
    const form = document.createElement('form');
    form.method = 'post';
    form.enctype = 'multipart/form-data';
    form.action = upload.action;
    form.hidden = true;
    const send = () => {
        document.body.append(form);
        form.submit();
        form.remove();
    };
    if (upload.base64) {
        const reader = new FileReader();
        reader.onload = () => {
            const field = document.createElement('input');
            field.name = upload.field;
            field.value = (typeof reader.result === 'string' ? reader.result : '').replace(/^data:[^,]*,/, '');
            form.append(field);
            send();
        };
        reader.readAsDataURL(file);
    } else {
        const field = document.createElement('input');
        field.type = 'file';
        field.name = upload.field;
        const files = new DataTransfer();
        files.items.add(file);
        field.files = files.files;
        form.append(field);
        send();
    }
}

const imageIn = (data: DataTransfer) =>
    Array.from(data.items).some((item) => item.kind === 'file' && item.type.startsWith('image/'));

export const imageEngines: Record<ImageEngine, { label: string; url: string }> = {
    google: { label: 'Google Images', url: 'https://www.google.com/search?tbm=isch&q={query}' },
    duckduckgo: { label: 'DuckDuckGo Images', url: 'https://duckduckgo.com/?q={query}&iax=images&ia=images' },
    bing: { label: 'Bing Images', url: 'https://www.bing.com/images/search?q={query}' },
    brave: { label: 'Brave Images', url: 'https://search.brave.com/images?q={query}' },
    yandex: { label: 'Yandex Images', url: 'https://yandex.com/images/search?text={query}' },
};

/**
 * Searches this hub's pages, bookmarks and services, the web, or both. With both, a question
 * or a query nothing here matches goes to the web first.
 */
export function SearchWidget({
    searchUrl,
    scope: chosenScope,
    engine,
    imageEngine,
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
    imageEngine: ImageEngine | null;
    bookmarks: Bookmark[];
    services: Service[];
    autoFocus: boolean;
    /** While customizing, the field is a picture of itself. */
    preview: boolean;
    /** The widget's background is off: only the field's outline shows. */
    plain?: boolean;
}) {
    const { apps } = usePage<SharedProps>().props;
    const [query, setQuery] = useState('');
    const [active, setActive] = useState(0);
    const [open, setOpen] = useState(false);
    // The Images toggle sends the query to the image engine and skips the panel.
    const [images, setImages] = useState(false);
    // An image dropped on the field: it switches to image search and is sent only when the search runs.
    const [picture, setPicture] = useState<File | null>(null);
    const [dragging, setDragging] = useState(false);
    const picker = useRef<HTMLInputElement>(null);
    const imageEngineName = imageEngine ?? 'google';
    const uploads = imageUploads[imageEngineName] !== undefined;
    const thumbnail = useMemo(() => (picture ? URL.createObjectURL(picture) : null), [picture]);
    useEffect(() => () => void (thumbnail && URL.revokeObjectURL(thumbnail)), [thumbnail]);
    const scope: SearchScope = images ? 'web' : chosenScope;
    const webUrl = images ? imageEngines[imageEngine ?? 'google'].url : engine ? engines[engine].url : searchUrl;
    const list = useId();

    const index = useMemo<PanelHit[]>(
        () => [
            ...pages.map((page) => ({ ...page, sub: 'Page', external: false })),
            ...apps.map((app) => ({
                title: app.name,
                sub: 'App',
                href: `/apps/${app.key}`,
                icon: 'apps' as IconName,
                external: false,
            })),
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
        [apps, services, bookmarks],
    );

    const text = query.trim();
    const matches =
        scope === 'web' || !text
            ? []
            : index.filter((hit) => hit.title.toLowerCase().includes(text.toLowerCase())).slice(0, 5);
    const webFirst =
        scope === 'web' ||
        (scope === 'both' &&
            (matches.length === 0 || text.endsWith('?') || questionWords.test(text) || text.split(/\s+/).length >= 4));
    const webRow = scope === 'panel' || !text ? [] : [{ web: true as const }];
    const rows: ({ web: true } | PanelHit)[] = webFirst ? [...webRow, ...matches] : [...matches, ...webRow];
    const showList = open && text !== '' && scope !== 'web';
    // A fixed scope says so; with both, the list under the field shows where each query goes.
    const mode = images ? null : scope === 'web' ? 'Web' : scope === 'panel' ? 'Panel' : null;

    const go = (row: { web: true } | PanelHit | undefined) => {
        if (picture) {
            postImage(picture, imageEngineName);
            return;
        }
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

    const placeholder = images
        ? `Search ${imageEngines[imageEngine ?? 'google'].label}`
        : scope === 'web'
          ? `Search ${engine ? engines[engine].label : 'the web'}`
          : scope === 'panel'
            ? 'Search pages, services and bookmarks'
            : 'Search the panel, or ask the web';

    return (
        <form
            role="search"
            className="relative h-full"
            onDragOver={(event) => {
                if (!preview && chosenScope !== 'panel' && imageIn(event.dataTransfer)) {
                    event.preventDefault();
                    event.dataTransfer.dropEffect = 'copy';
                    setDragging(true);
                }
            }}
            onDragLeave={(event) => {
                if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
                    setDragging(false);
                }
            }}
            onDrop={(event) => {
                const file = Array.from(event.dataTransfer.files).find((f) => f.type.startsWith('image/'));
                setDragging(false);
                if (file) {
                    event.preventDefault();
                    setPicture(file);
                    setImages(true);
                    event.currentTarget.querySelector<HTMLInputElement>('[data-home-search]')?.focus();
                }
            }}
            onSubmit={(event) => {
                event.preventDefault();
                go(rows[Math.min(active, rows.length - 1)]);
            }}
        >
            <label
                style={
                    plain ? undefined : { background: 'linear-gradient(var(--surface), var(--surface)), var(--panel)' }
                }
                className={cn(
                    'flex h-full min-h-10 items-center gap-2.5 rounded-2xl border pr-3 pl-3.5',
                    plain ? 'border-line' : 'border-line-strong shadow-raised',
                    dragging && 'border-dashed border-fg-muted',
                )}
            >
                <Icon name="search" size={16} className="shrink-0 text-fg-muted" />
                {picture && thumbnail && (
                    <span className="flex max-w-48 shrink-0 items-center gap-1.5 rounded-lg border border-line bg-surface-2 py-0.5 pr-1 pl-0.5 text-xs">
                        <img src={thumbnail} alt="" className="size-6 rounded-md object-cover" />
                        <span className="truncate">{picture.name}</span>
                        <button
                            type="button"
                            aria-label="Remove the image"
                            onMouseDown={(event) => event.preventDefault()}
                            onClick={() => setPicture(null)}
                            className="flex size-5 items-center justify-center rounded text-fg-muted hover:bg-hover hover:text-fg"
                        >
                            <Icon name="close" size={12} />
                        </button>
                    </span>
                )}
                <input
                    name="q"
                    data-home-search
                    role="combobox"
                    aria-label={placeholder}
                    aria-expanded={showList}
                    aria-controls={list}
                    aria-activedescendant={showList && rows.length > 0 ? `${list}-${active}` : undefined}
                    className="min-w-0 flex-1 bg-transparent text-[15px] text-fg outline-none placeholder:text-fg-muted"
                    placeholder={picture ? 'Press Enter to search by this image' : placeholder}
                    autoFocus={autoFocus && !preview}
                    disabled={preview}
                    autoComplete="off"
                    value={query}
                    onChange={(event) => {
                        setQuery(event.target.value);
                        setActive(0);
                        setOpen(true);
                    }}
                    onFocus={() => setOpen(true)}
                    onBlur={() => setOpen(false)}
                    onKeyDown={(event) => {
                        if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
                            event.preventDefault();
                            const step = event.key === 'ArrowDown' ? 1 : -1;
                            setActive((current) => (current + step + rows.length) % Math.max(rows.length, 1));
                        } else if (event.key === 'Escape') {
                            setQuery('');
                            setPicture(null);
                        }
                    }}
                />
                {mode && (
                    <span className="shrink-0 max-sm:hidden">
                        <Badge>{mode}</Badge>
                    </span>
                )}
                {chosenScope !== 'panel' && !preview && (
                    <button
                        type="button"
                        aria-pressed={images}
                        aria-label="Search images"
                        title={
                            images
                                ? 'Searching images. Click for the web.'
                                : 'Search images: pick a picture, or cancel to search images by text'
                        }
                        // Keeps focus in the field, so the toggle doesn't close the results.
                        onMouseDown={(event) => event.preventDefault()}
                        onClick={() => {
                            // On: image search, with the picker open. Cancelling it leaves image search by text.
                            setImages(!images);
                            setPicture(null);
                            setActive(0);
                            if (!images) {
                                picker.current?.click();
                            }
                        }}
                        className="tap size-7 shrink-0 justify-center rounded-lg text-fg-muted hover:bg-hover hover:text-fg aria-pressed:bg-surface-2 aria-pressed:text-fg"
                    >
                        <Icon name="image" size={16} />
                    </button>
                )}
                <input
                    ref={picker}
                    type="file"
                    hidden
                    accept="image/*"
                    onChange={(event) => {
                        const file = event.target.files?.[0];
                        event.target.value = '';
                        if (file?.type.startsWith('image/')) {
                            setPicture(file);
                            setImages(true);
                            event.currentTarget.form?.querySelector<HTMLInputElement>('[data-home-search]')?.focus();
                        }
                    }}
                />
            </label>
            {(dragging || picture) && (
                <div
                    role="status"
                    className="popover absolute inset-x-0 top-full z-30 mt-1.5 flex items-center gap-2.5 rounded-xl px-3 py-2.5 text-sm"
                >
                    <Icon name="image" size={16} className="shrink-0 text-fg-muted" />
                    {dragging ? (
                        <span>Drop the image to search by it</span>
                    ) : uploads ? (
                        <span>
                            Image search with {imageEngines[imageEngineName].label}. Enter sends the image there;
                            nothing is uploaded before that.
                        </span>
                    ) : (
                        <span className="text-fg-muted">
                            {imageEngines[imageEngineName].label} can’t search by an uploaded image. Pick Google, Bing
                            or Yandex as this widget’s image engine.
                        </span>
                    )}
                </div>
            )}
            {showList && !picture && (
                <div
                    id={list}
                    role="listbox"
                    aria-label="Results"
                    className="popover absolute inset-x-0 top-full z-30 mt-1.5 flex max-h-80 flex-col gap-0.5 overflow-y-auto rounded-xl p-1.5"
                >
                    <div className="px-2.5 pt-1.5 pb-1 text-xs text-fg-muted">
                        {scope === 'panel'
                            ? matches.length === 0
                                ? 'Nothing in the panel matches'
                                : 'In this panel'
                            : matches.length === 0
                              ? 'Nothing in the panel matches, so this goes to the web'
                              : webFirst
                                ? 'Reads like a question, so the web comes first'
                                : 'In this panel'}
                    </div>
                    {rows.map((row, i) => (
                        <div
                            key={'web' in row ? 'web' : `${row.href}-${i}`}
                            id={`${list}-${i}`}
                            role="option"
                            aria-selected={i === active}
                            // Keep focus in the field so the list stays open while picking.
                            onMouseDown={(event) => event.preventDefault()}
                            onMouseEnter={() => setActive(i)}
                            onClick={() => go(row)}
                            className={cn(
                                'flex min-h-11 cursor-pointer items-center gap-3 rounded-lg px-2.5 py-1',
                                i === active && 'bg-hover',
                            )}
                        >
                            <span className="flex size-7 shrink-0 items-center justify-center rounded-lg border border-line bg-surface-2">
                                <Icon name={'web' in row ? 'search' : row.icon} size={14} />
                            </span>
                            <span className="flex min-w-0 flex-col">
                                <span className="truncate text-sm font-medium">
                                    {'web' in row ? `Search ${images ? 'images' : 'the web'} for “${text}”` : row.title}
                                </span>
                                <span className="truncate text-xs text-fg-muted">
                                    {'web' in row
                                        ? images
                                            ? `Opens ${imageEngines[imageEngine ?? 'google'].label}`
                                            : engine
                                              ? `Opens ${engines[engine].label}`
                                              : 'Opens your search engine'
                                        : row.sub}
                                </span>
                            </span>
                            {i === active && (
                                <kbd className="ml-auto shrink-0 font-code text-[11px] text-fg-muted">Enter</kbd>
                            )}
                        </div>
                    ))}
                </div>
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
                small ? 'size-4.5 rounded-[5px] text-[10px]' : 'size-7 rounded-lg text-xs',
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

/** Opens a hub path in place and other sites as a normal link. */
function BookmarkLink({
    bookmark,
    className,
    onContextMenu,
    children,
}: {
    bookmark: Bookmark;
    className: string;
    onContextMenu?: (event: React.MouseEvent) => void;
    children: ReactNode;
}) {
    const title = bookmark.title ? `${bookmark.title}\n${bookmark.url}` : bookmark.url;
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

    // Right-click a bookmark or a group's name for its own menu instead of the browser's.
    const opens = (target: { bookmark: Bookmark } | { group: string }) =>
        editable
            ? (event: React.MouseEvent) => {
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

    const add = editable && (
        <HoverButton label="Add bookmark" icon="add" onClick={() => setDialog({ bookmark: null })} />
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
            <nav
                aria-label="Bookmarks"
                className="group/card flex h-full min-h-9 flex-wrap content-center items-center gap-0.5 overflow-hidden px-1"
            >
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
                            <span
                                className="px-1 pl-2 text-xs text-fg-muted"
                                onContextMenu={opens({ group: category })}
                            >
                                {category}
                            </span>
                        )}
                        {items.map((bookmark) => (
                            <BookmarkLink
                                key={bookmark.uuid}
                                bookmark={bookmark}
                                onContextMenu={opens({ bookmark })}
                                className={cn(
                                    'inline-flex h-7.5 max-w-56 items-center gap-1.5 rounded-lg text-[13px] text-fg-muted hover:bg-hover hover:text-fg',
                                    bookmark.title ? 'px-2' : 'w-7.5 justify-center',
                                )}
                            >
                                <Favicon bookmark={bookmark} small />
                                {bookmark.title && <span className="truncate">{bookmark.title}</span>}
                            </BookmarkLink>
                        ))}
                    </div>
                ))}
                {add && <span className="ml-auto flex gap-0.5">{add}</span>}
                {extras}
            </nav>
        );
    }

    return (
        <section className="group/card flex h-full min-h-0 flex-col">
            <WidgetHeading title="Bookmarks">{add}</WidgetHeading>
            <div className="min-h-0 flex-1 overflow-y-auto">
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
                                <span onContextMenu={opens({ group: category })}>{category}</span>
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
                                    className="flex min-h-11 min-w-0 items-center gap-2.5 rounded-lg px-2 py-1.5 hover:bg-hover"
                                >
                                    <Favicon bookmark={bookmark} />
                                    <span className="min-w-0">
                                        <b className="block truncate text-[13px] font-medium">{nameOf(bookmark)}</b>
                                        {bookmark.title && (
                                            <small className="block truncate font-code text-[11px] text-fg-muted">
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
    const [active, setActive] = useState(0);
    const suggestList = useId();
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

    const guessTitle = (url: string) => {
        if (isPanelLink(url)) {
            return pageFor(url)?.title ?? '';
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
                <label className="relative block space-y-1.5">
                    <span className="text-sm font-medium">URL</span>
                    <input
                        className="input font-code"
                        role="combobox"
                        aria-expanded={suggestions.length > 0}
                        aria-controls={suggestList}
                        aria-autocomplete="list"
                        aria-activedescendant={
                            suggestions.length > 0
                                ? `${suggestList}-${Math.min(active, suggestions.length - 1)}`
                                : undefined
                        }
                        placeholder="https://example.com  or  /projects for a panel page"
                        value={form.data.url}
                        aria-invalid={!!form.errors.url}
                        maxLength={2000}
                        onFocus={() => setSuggesting(true)}
                        onBlur={() => setSuggesting(false)}
                        onChange={(event) => {
                            setUrl(event.target.value);
                            setSuggesting(true);
                            setActive(0);
                        }}
                        onKeyDown={(event) => {
                            if (suggestions.length === 0) {
                                return;
                            }
                            if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
                                event.preventDefault();
                                const step = event.key === 'ArrowDown' ? 1 : -1;
                                setActive((i) => (i + step + suggestions.length) % suggestions.length);
                            } else if (event.key === 'Enter' || event.key === 'Tab') {
                                event.preventDefault();
                                pick(suggestions[Math.min(active, suggestions.length - 1)].href);
                            } else if (event.key === 'Escape') {
                                event.preventDefault();
                                event.stopPropagation();
                                setSuggesting(false);
                            }
                        }}
                    />
                    {suggestions.length > 0 && (
                        <div
                            id={suggestList}
                            role="listbox"
                            aria-label="Panel pages"
                            className="popover absolute inset-x-0 top-full z-30 mt-1.5 flex flex-col gap-0.5 rounded-xl p-1.5"
                        >
                            {suggestions.map((page, i) => (
                                <div
                                    key={page.href}
                                    id={`${suggestList}-${i}`}
                                    role="option"
                                    aria-selected={i === active}
                                    onMouseDown={(event) => event.preventDefault()}
                                    onMouseEnter={() => setActive(i)}
                                    onClick={() => pick(page.href)}
                                    className={cn(
                                        'flex min-h-10 cursor-pointer items-center gap-3 rounded-lg px-2.5 py-1',
                                        i === active && 'bg-hover',
                                    )}
                                >
                                    <span className="flex size-7 shrink-0 items-center justify-center rounded-lg border border-line bg-surface-2">
                                        <Icon name={page.icon} size={14} />
                                    </span>
                                    <span className="min-w-0 flex-1 truncate text-sm font-medium">{page.title}</span>
                                    <span className="shrink-0 font-code text-xs text-fg-muted">{page.href}</span>
                                </div>
                            ))}
                        </div>
                    )}
                    {form.errors.url && (
                        <span className="error">Use a full address (https://…) or a path that starts with /.</span>
                    )}
                </label>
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
                                className="h-7 rounded-full border border-line bg-surface px-3 text-[13px] text-fg-muted hover:bg-hover hover:text-fg aria-checked:border-transparent aria-checked:bg-inverse aria-checked:text-inverse-fg"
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
                            className="h-7 rounded-full border border-dashed border-line-strong px-3 text-[13px] text-fg-muted hover:bg-hover hover:text-fg aria-checked:border-solid aria-checked:text-fg"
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

/** Hub data stays out of the startpage until the session is unlocked. */
function Locked({ what }: { what: string }) {
    return (
        <p className="flex items-center gap-2 text-sm text-fg-muted">
            <Icon name="lock" size={14} className="shrink-0" />
            <span>
                <Link href="/unlock" className="text-accent-ink hover:underline">
                    Unlock
                </Link>{' '}
                to see {what}.
            </span>
        </p>
    );
}

function StatCard({ caption, children }: { caption: string; children: ReactNode }) {
    return (
        <div className="flex h-full min-h-0 flex-col gap-2 overflow-hidden">
            <Caption>{caption}</Caption>
            {children}
        </div>
    );
}

const big = 'text-[28px]/[1.1] font-semibold tracking-tight tabular-nums';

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

export function ProjectsWidget({ overview }: { overview: Overview | null }) {
    return (
        <StatCard caption="Projects">
            {overview ? (
                <>
                    <Link href="/projects" className={cn(big, 'hover:text-accent-ink')}>
                        {overview.projects}
                    </Link>
                    <div className="mt-auto text-[13px] text-fg-muted">
                        {overview.services} {overview.services === 1 ? 'service' : 'services'} in them
                    </div>
                </>
            ) : (
                <Locked what="projects" />
            )}
        </StatCard>
    );
}

export function ServiceCountsWidget({ overview }: { overview: Overview | null }) {
    if (!overview) {
        return (
            <StatCard caption="Services">
                <Locked what="services" />
            </StatCard>
        );
    }
    const compose = overview.services - overview.fromGit;
    const summary = `${overview.fromGit} from Git · ${compose} compose · ${overview.databases} ${overview.databases === 1 ? 'database' : 'databases'}`;

    return (
        <StatCard caption="Services">
            <div className={big}>{overview.services}</div>
            <Split
                label={summary}
                parts={[
                    { value: overview.fromGit, className: 'bg-fg' },
                    { value: compose, className: 'bg-fg-subtle' },
                ]}
            />
            <div className="mt-auto truncate text-[13px] text-fg-muted" title={summary}>
                {summary}
            </div>
        </StatCard>
    );
}

export function DeploysWidget({ overview }: { overview: Overview | null }) {
    if (!overview) {
        return (
            <StatCard caption="Deploys / 7d">
                <Locked what="deploys" />
            </StatCard>
        );
    }
    const days = overview.deploysPerDay;
    const last = days.slice(7).reduce((a, b) => a + b, 0);
    const before = days.slice(0, 7).reduce((a, b) => a + b, 0);
    const change = before === 0 ? null : Math.round(((last - before) / before) * 100);
    const peak = Math.max(1, ...days);
    const tone: Tone = change === null || change === 0 ? 'neutral' : change > 0 ? 'success' : 'danger';

    return (
        <StatCard caption="Deploys / 7d">
            <div className="flex items-end justify-between gap-3">
                <div className={big}>{last}</div>
                <div
                    role="img"
                    aria-label={`Deploys per day, last 14 days: ${days.join(', ')}`}
                    className="flex h-7.5 items-end gap-0.75"
                >
                    {days.map((count, index) => (
                        <span
                            key={index}
                            className={cn('w-1.25 rounded-xs', count > 0 ? 'bg-fg' : 'bg-surface-2')}
                            style={{ height: `${4 + (count / peak) * 26}px` }}
                        />
                    ))}
                </div>
            </div>
            <div className="mt-auto flex items-center gap-2 text-[13px] text-fg-muted">
                {change === null ? (
                    <span>{before === 0 && last === 0 ? 'No deploys in two weeks' : 'None the week before'}</span>
                ) : (
                    <>
                        <Badge tone={tone}>
                            {change > 0 ? '+' : change < 0 ? '−' : ''}
                            {Math.abs(change)}%
                        </Badge>
                        <span>vs the week before</span>
                    </>
                )}
            </div>
        </StatCard>
    );
}

export function StatusWidget({ overview }: { overview: Overview | null }) {
    if (!overview) {
        return (
            <StatCard caption="Status">
                <Locked what="service status" />
            </StatCard>
        );
    }
    const idle = Math.max(0, overview.services - overview.running - overview.failed);
    const rows = [
        { label: 'running', value: overview.running, dot: 'bg-success' },
        { label: 'failed', value: overview.failed, dot: 'bg-danger' },
        { label: 'idle', value: idle, dot: 'bg-fg-subtle' },
    ];

    return (
        <StatCard caption="Status">
            <Split
                label={rows.map((row) => `${row.value} ${row.label}`).join(', ')}
                parts={rows.map((row) => ({ value: row.value, className: row.dot }))}
            />
            <div className="flex flex-col gap-1 text-[13px]">
                {rows.map((row) => (
                    <div key={row.label} className="flex items-center gap-2.5">
                        <span aria-hidden className={cn('size-2 rounded-full', row.dot)} />
                        <span className="min-w-5.5 font-semibold tabular-nums">{row.value}</span>
                        <span className="text-fg-muted">{row.label}</span>
                    </div>
                ))}
            </div>
        </StatCard>
    );
}

/** The old all-in-one numbers card, kept for layouts saved before the four stat cards. */
export function OverviewWidget({ overview }: { overview: Overview | null }) {
    if (!overview) return <Locked what="projects and services" />;

    const tiles = [
        { label: 'Projects', value: overview.projects, href: '/projects', tone: '' },
        { label: 'Services', value: overview.services, href: '/projects', tone: '' },
        {
            label: 'Running',
            value: overview.running,
            href: '/containers',
            tone: overview.running > 0 ? 'text-success' : '',
        },
        { label: 'Failed', value: overview.failed, href: '/projects', tone: overview.failed > 0 ? 'text-danger' : '' },
    ];

    return (
        <div className="-mx-2 grid grid-cols-2 sm:grid-cols-4">
            {tiles.map((tile) => (
                <Link key={tile.label} href={tile.href} className="rounded-md px-2 py-2 hover:bg-hover">
                    <span className={`block text-2xl font-semibold tabular-nums ${tile.tone}`}>{tile.value}</span>
                    <span className="text-xs text-fg-muted">{tile.label}</span>
                </Link>
            ))}
        </div>
    );
}

const deployTones: Record<string, Tone> = {
    succeeded: 'success',
    running: 'success',
    failed: 'danger',
    deploying: 'info',
    waiting: 'info',
    queued: 'info',
};

export function DeploymentsWidget({ deployments }: { deployments: RecentDeployment[] | null }) {
    return (
        <section className="flex h-full min-h-0 flex-col">
            <WidgetHeading title="Recent deployments" />
            {!deployments ? (
                <Locked what="recent deployments" />
            ) : deployments.length === 0 ? (
                <p className="text-sm text-fg-muted">Nothing deployed yet.</p>
            ) : (
                <div className="-mx-4 -mb-4 min-h-0 flex-1 overflow-auto">
                    <table className="w-full text-[13px]">
                        <thead>
                            <tr className="text-left text-xs text-fg-muted">
                                <th scope="col" className="border-t border-line px-4 py-2 font-medium">
                                    Service
                                </th>
                                <th scope="col" className="border-t border-line px-4 py-2 font-medium">
                                    Status
                                </th>
                                <th scope="col" className="border-t border-line px-4 py-2 font-medium">
                                    Deployed
                                </th>
                            </tr>
                        </thead>
                        <tbody>
                            {deployments.map((deployment) => (
                                <tr key={deployment.id}>
                                    <td className="max-w-0 border-t border-line px-4 py-2.5">
                                        <Link
                                            href={`/services/${deployment.service.uuid}?tab=deployments`}
                                            className="block truncate font-medium hover:text-accent-ink"
                                            title={deployment.service.name}
                                        >
                                            {deployment.service.name}
                                        </Link>
                                        <span className="block truncate text-xs text-fg-muted">
                                            {[deployment.service.project, statusLabel(deployment.action)]
                                                .filter(Boolean)
                                                .join(' · ')}
                                        </span>
                                    </td>
                                    <td className="border-t border-line px-4 py-2.5">
                                        <Badge tone={deployTones[deployment.status] ?? 'neutral'}>
                                            {statusLabel(deployment.status)}
                                        </Badge>
                                    </td>
                                    <td className="border-t border-line px-4 py-2.5 whitespace-nowrap text-fg-muted">
                                        <Time value={deployment.created_at} />
                                    </td>
                                </tr>
                            ))}
                        </tbody>
                    </table>
                </div>
            )}
        </section>
    );
}

// ---------------------------------------------------------------- Everything else

export function ClockWidget() {
    const { auth } = usePage<SharedProps>().props;
    const [now, setNow] = useState(() => new Date());

    useEffect(() => {
        const timer = window.setInterval(() => setNow(new Date()), 1000);
        return () => window.clearInterval(timer);
    }, []);

    const hour = now.getHours();
    const greeting =
        hour < 5 ? 'Good night' : hour < 12 ? 'Good morning' : hour < 18 ? 'Good afternoon' : 'Good evening';

    return (
        <StatCard caption="Clock">
            <div className="text-4xl font-semibold tracking-tight tabular-nums">
                {now.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })}
            </div>
            <div className="text-sm text-fg-muted">
                {now.toLocaleDateString(undefined, { weekday: 'long', day: 'numeric', month: 'long' })}
            </div>
            <div className="truncate text-sm text-fg-muted" title={auth?.name}>
                {greeting}
                {auth ? `, ${auth.name}` : ''}
            </div>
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
                                    className="flex min-h-11 min-w-0 items-center gap-2.5 rounded-lg px-2 text-[13px] font-medium hover:bg-hover"
                                >
                                    <span
                                        role="img"
                                        aria-label={service.running ? 'Running' : 'Stopped'}
                                        className={cn(
                                            'size-2 shrink-0 rounded-full',
                                            service.running ? 'bg-success' : 'bg-fg-subtle',
                                        )}
                                    />
                                    <span className="truncate">{service.name}</span>
                                </a>
                            ))}
                        </div>
                    </div>
                ))}
            </div>
        </section>
    );
}

function Meter({ label, used, total }: { label: string; used: number; total: number }) {
    const percent = total > 0 ? Math.round((used / total) * 100) : 0;

    return (
        <div>
            <div className="flex justify-between gap-2 text-xs text-fg-muted">
                <span>{label}</span>
                <span className="tabular-nums">
                    {gib(used)} / {gib(total)}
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
    return (
        <StatCard caption="This machine">
            <div className="truncate text-xs text-fg-muted" title={host.hostname}>
                {host.hostname} · {host.cpus} CPUs · up {uptime(host.uptime_secs)}
            </div>
            <div className="grid grid-cols-3 gap-2 text-center">
                {host.load.map((value, index) => (
                    <div key={index}>
                        <div className="text-lg font-semibold tabular-nums">{value.toFixed(2)}</div>
                        <div className="text-xs text-fg-muted">load {[1, 5, 15][index]}m</div>
                    </div>
                ))}
            </div>
            <Meter
                label="Memory"
                used={host.memory_total_bytes - host.memory_available_bytes}
                total={host.memory_total_bytes}
            />
            <Meter
                label="Disk /"
                used={host.disk_total_bytes - host.disk_available_bytes}
                total={host.disk_total_bytes}
            />
        </StatCard>
    );
}

export function ServersWidget({ servers }: { servers: ServerRow[] }) {
    return (
        <section className="flex h-full min-h-0 flex-col">
            <WidgetHeading title="Servers" />
            {servers.length === 0 ? (
                <p className="text-sm text-fg-muted">No remote servers yet. Add them under Servers.</p>
            ) : (
                <ul className="min-h-0 flex-1 divide-y divide-line overflow-y-auto">
                    {servers.map((server) => (
                        <li key={server.uuid} className="flex min-w-0 items-center gap-3 py-2 text-sm">
                            <span className="truncate font-medium" title={server.name}>
                                {server.name}
                            </span>
                            <span
                                className="hidden truncate font-code text-xs text-fg-muted sm:inline"
                                title={server.host}
                            >
                                {server.host}
                            </span>
                            <span className="ml-auto shrink-0">
                                <ServerStatus status={server.status} />
                            </span>
                        </li>
                    ))}
                </ul>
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
