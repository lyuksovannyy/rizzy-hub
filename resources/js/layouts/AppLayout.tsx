import { Link, router, usePage } from '@inertiajs/react';
import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import Breadcrumb from '@/components/Breadcrumb';
import type { Crumb } from '@/components/Breadcrumb';
import ConfirmHost from '@/components/ConfirmHost';
import Flash from '@/components/Flash';
import NotificationBell, { NotificationMark, NotificationMenuItem } from '@/components/NotificationBell';
import PanelChrome from '@/components/PanelChrome';
import PanelName from '@/components/PanelName';
import PanelSearch from '@/components/PanelSearch';
import { settingsTabs } from '@/components/SettingsTabs';
import UnlockBadge from '@/components/UnlockBadge';
import UnlockDialog from '@/components/UnlockDialog';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuSeparator,
    DropdownMenuTrigger,
} from '@/components/ui/base/dropdown-menu';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import { sections } from '@/components/ui/SectionNav';
import { MenuChoice } from '@/components/ui/Menu';
import ThemeToggle, { themeModes, useTheme } from '@/components/ui/ThemeToggle';
import { crampedQuery, desktopQuery, phoneQuery, useMedia } from '@/lib/media';
import { setHubZone } from '@/lib/time';
import { forgetDrafts } from '@/lib/textDraft';
import { unlockFirst, useReloadWhenLocked, useUnlocked } from '@/lib/unlock';
import { cn } from '@/lib/utils';
import { opensPage, pathOf } from '@/lib/visit';
import type { SharedProps } from '@/types';

const nav: { href: string; label: string; icon: IconName; covers?: string[] }[] = [
    { href: '/', label: 'Home', icon: 'home' },
    {
        href: '/projects',
        label: 'Projects',
        icon: 'projects',
        covers: ['/projects', '/services', '/databases', '/deployments'],
    },
    // Single sign-on is Authentik's page, one of the apps.
    { href: '/apps', label: 'Supported services', icon: 'apps', covers: ['/apps', '/sso'] },
    {
        href: '/containers',
        label: 'Containers',
        icon: 'containers',
        covers: sections.containers.map((tab) => tab.href),
    },
    { href: '/servers', label: 'Servers', icon: 'servers' },
    { href: '/hosts', label: 'Network', icon: 'domains', covers: sections.network.map((tab) => tab.href) },
    { href: '/backups', label: 'Backups', icon: 'backups', covers: sections.backups.map((tab) => tab.href) },
];

/** Pages that sit under a sidebar entry without being a tab of it. */
const settingsCovers = ['/settings', '/git', '/appearance'];

function isActive(href: string, path: string, covers: string[] = [href]): boolean {
    return href === '/' ? path === '/' : covers.some((prefix) => path.startsWith(prefix));
}

const sidebarKey = 'rizzy:sidebar';

/**
 * Folding the sidebar lays the page out once, in its new place; then the sidebar and the page slide
 * there from where they were. Measured each time, so a second press turns a running slide around.
 */
function useSlide(moved: boolean) {
    const aside = useRef<HTMLElement>(null);
    const page = useRef<HTMLDivElement>(null);
    const from = useRef<number | null>(null);
    const slides = useRef<Animation[]>([]);

    useLayoutEffect(() => {
        if (from.current === null || !aside.current) return;
        slides.current.forEach((slide) => slide.cancel());
        const away = from.current - aside.current.getBoundingClientRect().left;
        from.current = null;
        if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
        const style = getComputedStyle(document.documentElement);
        const time = style.getPropertyValue('--motion-base');
        slides.current = [aside.current, page.current!].map((part) =>
            part.animate([{ translate: `${away}px` }, { translate: '0px' }], {
                duration: parseFloat(time) * (time.endsWith('ms') ? 1 : 1000),
                easing: style.getPropertyValue('--ease-drawer'),
            }),
        );
    }, [moved]);

    const start = () => {
        from.current = aside.current?.getBoundingClientRect().left ?? null;
    };
    return { aside, page, start };
}

/** What the open page tells the shell around it. */
interface PageInfo {
    title?: string;
    crumbs: Crumb[];
}

const Describe = createContext<((info: PageInfo) => void) | null>(null);

/** What every page wraps itself in: it names the page. What stands around it is the `PanelShell`. */
export default function AppLayout({
    title,
    crumbs,
    children,
}: {
    /** The document title. */
    title?: string;
    /** The pages between the section and this one, ending with this page. The section comes from the URL. */
    crumbs?: Crumb[];
    children: ReactNode;
}) {
    const describe = useContext(Describe);
    // Pages write their crumbs inline, so they are compared by what they say.
    const said = JSON.stringify({ title, crumbs: crumbs ?? [] });
    // Before the browser paints, so the top bar never shows the page before.
    useLayoutEffect(() => describe?.(JSON.parse(said) as PageInfo), [describe, said]);

    return children;
}

/**
 * The sidebar, the top bar and the page panel. `app.tsx` mounts it once around every signed-in page,
 * so a visit replaces only the page: the sidebar keeps its place, its scroll and the focus.
 */
export function PanelShell({ children }: { children: ReactNode }) {
    const [{ title, crumbs }, describe] = useState<PageInfo>({ crumbs: [] });
    const { auth, appearance, hubTimezone } = usePage<SharedProps>().props;
    // Before the page inside renders a time.
    setHubZone(hubTimezone);
    const locked = !useUnlocked();
    useReloadWhenLocked();
    const path = pathOf(usePage().url);
    const [navOpen, setNavOpen] = useState(false);
    const desktop = useMedia(desktopQuery, true);
    const phone = useMedia(phoneQuery);
    const cramped = useMedia(crampedQuery);
    const toggle = useRef<HTMLButtonElement>(null);
    const closeButton = useRef<HTMLButtonElement>(null);
    // Desktop only: the sidebar can be folded away, and stays folded across pages and reloads.
    const [folded, setFolded] = useState(
        () => typeof window !== 'undefined' && localStorage.getItem(sidebarKey) === 'folded',
    );
    const slide = useSlide(folded);
    const glass = appearance.background !== null;
    const arrived = useArrival(path, title);

    useEffect(() => setNavOpen(false), [path]);
    // Choosing the page that is already open leaves the path as it was, and Inertia sends no `navigate` for it.
    useEffect(
        () => router.on('finish', ({ detail: { visit } }) => visit.completed && opensPage(visit) && setNavOpen(false)),
        [],
    );

    // The phone drawer is modal: focus moves in, the page behind stops scrolling, and focus returns to the toggle.
    useEffect(() => {
        if (!navOpen || desktop) {
            return;
        }

        const returnTo = toggle.current;
        const close = (event: KeyboardEvent) => event.key === 'Escape' && setNavOpen(false);
        window.addEventListener('keydown', close);
        document.body.style.overflow = 'hidden';
        closeButton.current?.focus();

        return () => {
            window.removeEventListener('keydown', close);
            document.body.style.overflow = '';
            returnTo?.focus();
        };
    }, [navOpen, desktop]);

    const toggleSidebar = () => {
        if (!desktop) {
            setNavOpen(true);
            return;
        }
        slide.start();
        localStorage.setItem(sidebarKey, folded ? 'open' : 'folded');
        setFolded(!folded);
    };

    return (
        <div className="flex min-h-screen flex-col overflow-x-clip lg:flex-row lg:gap-2 lg:p-2">
            <a href="#main" className="skip-link">
                Skip to content
            </a>
            <PanelChrome title={title} />
            <p role="status" className="sr-only">
                {arrived}
            </p>
            {/* A question about a page goes with the page. */}
            <ConfirmHost key={path} />
            <UnlockDialog />

            <aside
                ref={slide.aside}
                inert={desktop ? folded : !navOpen}
                aria-modal={!desktop && navOpen ? true : undefined}
                role={!desktop && navOpen ? 'dialog' : undefined}
                aria-label={!desktop && navOpen ? 'Navigation' : undefined}
                className={cn(
                    'fixed inset-y-0 left-0 z-30 flex w-64 flex-col gap-0.5 border-r border-line bg-popover p-3 backdrop-blur-2xl transition-[translate] ease-[var(--ease-drawer)] motion-reduce:transition-none',
                    navOpen ? 'duration-(--motion-slow)' : 'duration-(--motion-base)',
                    'lg:sticky lg:top-2 lg:left-auto lg:h-[calc(100vh-1rem)] lg:translate-x-0 lg:rounded-2xl lg:border lg:shadow-raised',
                    glass ? 'lg:bg-sidebar/75 lg:backdrop-blur-xl' : 'lg:bg-sidebar lg:backdrop-blur-none',
                    navOpen ? 'translate-x-0' : '-translate-x-full',
                    // Folded, it stands past the left edge; `useSlide` moves it there.
                    'lg:transition-[opacity,visibility] lg:duration-(--motion-base) lg:motion-reduce:transition-none',
                    folded && 'lg:invisible lg:-ml-66 lg:opacity-0',
                )}
            >
                <div className="mb-2 flex items-center gap-1">
                    <Link
                        href="/"
                        className="flex h-11 min-w-0 flex-1 items-center gap-2.5 rounded-[calc(var(--radius)*1.25)] px-2 text-sm font-semibold hover:bg-hover"
                    >
                        <PanelMark />
                        <span className="min-w-0 truncate">
                            <PanelName />
                        </span>
                    </Link>
                    <button
                        ref={closeButton}
                        type="button"
                        aria-label="Close navigation"
                        onClick={() => setNavOpen(false)}
                        className="tap justify-center rounded-[calc(var(--radius)*1.25)] p-2.5 text-fg-muted hover:bg-hover hover:text-fg lg:hidden"
                    >
                        <Icon name="close" />
                    </button>
                </div>
                <PanelSearch />
                <nav aria-label="Main" className="-mx-1 flex-1 space-y-0.5 overflow-y-auto px-1 text-sm">
                    {nav.map((item) => (
                        <NavLink
                            key={item.href}
                            href={item.href}
                            active={isActive(item.href, path, item.covers)}
                            locked={locked && item.href !== '/'}
                            icon={
                                <Icon
                                    name={item.icon}
                                    className={isActive(item.href, path, item.covers) ? 'text-accent-ink' : ''}
                                />
                            }
                        >
                            {item.label}
                        </NavLink>
                    ))}
                </nav>
                <NavLink
                    href="/settings"
                    active={isActive('/settings', path, settingsCovers)}
                    locked={locked}
                    icon={
                        <Icon
                            name="settings"
                            className={isActive('/settings', path, settingsCovers) ? 'text-accent-ink' : ''}
                        />
                    }
                >
                    Settings
                </NavLink>
            </aside>

            <div
                className={cn(
                    'fixed inset-0 z-20 bg-black/60 transition-opacity duration-(--motion-base) lg:hidden',
                    !navOpen && 'pointer-events-none opacity-0',
                )}
                onClick={() => setNavOpen(false)}
            />

            <div ref={slide.page} className="flex min-w-0 flex-1 flex-col lg:gap-2" inert={!desktop && navOpen}>
                {/* Sticky and backed at every width, so whether full access is unlocked (and Lock now) stays readable and never scrolls away, even over a background image. */}
                <div
                    className={cn(
                        'top-bar sticky top-0 z-10 flex min-h-11 items-center gap-3 px-3 py-2 max-sm:gap-1 max-sm:px-1 lg:-mt-2 lg:pt-2 lg:pr-1 lg:pb-1 lg:pl-2',
                        glass ? 'bg-sidebar/85 backdrop-blur-xl' : 'bg-bg/85 backdrop-blur',
                    )}
                >
                    <button
                        ref={toggle}
                        type="button"
                        aria-label={folded ? 'Show the sidebar' : 'Toggle the sidebar'}
                        aria-expanded={desktop ? !folded : navOpen}
                        onClick={toggleSidebar}
                        className="tap justify-center rounded-lg p-2 text-fg-muted hover:bg-hover hover:text-fg max-[22rem]:p-1"
                    >
                        <Icon name="sidebar" />
                    </button>
                    <span aria-hidden className="h-4 w-px shrink-0 bg-line-strong max-sm:hidden" />
                    <SectionTrail path={path} crumbs={crumbs} locked={locked} />
                    <div className="ml-auto flex shrink-0 items-center gap-1 max-sm:gap-0">
                        <UnlockBadge />
                        {/* A phone needs the room for the page's name, so the theme moves into the account menu; so does the bell where even that is not enough. */}
                        {!cramped && <TopBarNotifications />}
                        {!phone && <ThemeToggle />}
                        {auth && (
                            <AccountMenu
                                name={auth.name}
                                email={auth.email}
                                locked={locked}
                                withTheme={phone}
                                withBell={cramped}
                            />
                        )}
                    </div>
                </div>
                <main
                    id="main"
                    tabIndex={-1}
                    className={cn(
                        'relative min-h-0 flex-1 overflow-clip focus:outline-none lg:rounded-2xl lg:border lg:border-line',
                        glass ? 'lg:bg-panel/70 lg:backdrop-blur-xl' : 'bg-panel',
                    )}
                >
                    {/* The accent, once, as a soft light at the top of the page. */}
                    {!glass && (
                        <div
                            aria-hidden
                            className="pointer-events-none absolute -top-52 left-1/2 h-90 w-[min(760px,100%)] -translate-x-1/2 rounded-full bg-accent opacity-(--glow) blur-[100px]"
                        />
                    )}
                    {/* One column for every page: the same width and gutters, so content starts at the same edge. */}
                    <div className="relative mx-auto max-w-7xl space-y-6 px-4 py-6 sm:px-6 lg:px-8 lg:py-8">
                        <Flash />
                        <Describe value={describe}>{children}</Describe>
                    </div>
                </main>
            </div>
        </div>
    );
}

/** Long enough for a dialog that led here to have closed and given its focus back. */
const SETTLED = 150;

/**
 * Says the name of a page that was just opened, and puts the keyboard at its start when the link that
 * led to it went away with the old page. A sidebar entry keeps the focus, and so does a page's own first field.
 */
function useArrival(path: string, title?: string): string {
    const [arrived, setArrived] = useState('');
    const shown = useRef(path);
    const name = useRef(title);
    name.current = title;

    useEffect(() => {
        if (shown.current === path) return;
        shown.current = path;
        const timer = setTimeout(() => {
            setArrived(name.current ?? '');
            if (document.activeElement === document.body) {
                document.getElementById('main')?.focus({ preventScroll: true });
            }
        }, SETTLED);
        return () => clearTimeout(timer);
    }, [path]);

    return arrived;
}

/** The slot for the notification bell, between the unlock badge and the theme. A cramped bar has it in the account menu. */
function TopBarNotifications() {
    return <NotificationBell />;
}

/**
 * The breadcrumb's first step, read from the URL: the sidebar entry the page lives under, then the
 * tab inside a grouped section (Network › Public DNS), then whatever the page passed.
 */
function SectionTrail({ path, crumbs, locked }: { path: string; crumbs: Crumb[]; locked: boolean }) {
    const active = (href: string) => path === href || path.startsWith(`${href}/`);

    if (active('/notifications')) {
        return (
            <Breadcrumb
                icon={<Icon name="bell" />}
                section={{ label: 'Notifications', href: '/notifications' }}
                crumbs={crumbs}
                path={path}
                locked={locked}
            />
        );
    }
    if (settingsCovers.some(active)) {
        // The first one is Settings itself, so any other that fits goes before it.
        const tab = settingsTabs.filter(({ href }) => active(href)).at(-1);
        return (
            <Breadcrumb
                icon={<Icon name="settings" />}
                section={{ label: 'Settings', href: '/settings' }}
                crumbs={tab ? [tab, ...crumbs] : crumbs}
                path={path}
                locked={locked}
            />
        );
    }

    const item = nav.find((candidate) => (candidate.covers ?? [candidate.href]).some(active)) ?? nav[0];
    const group = Object.values(sections).find((tabs) => tabs.some((tab) => tab.href === item.href));
    const tab = group?.find((candidate) => active(candidate.href) && candidate.label !== item.label);

    return (
        <Breadcrumb
            icon={<Icon name={item.icon} />}
            section={{ label: item.label, href: item.href }}
            crumbs={tab ? [{ label: tab.label, href: tab.href }, ...crumbs] : crumbs}
            path={path}
            locked={locked}
        />
    );
}

/** The panel's first letter on a tile, beside its name: the owner's favicon when they set one. */
function PanelMark() {
    const { appearance, appName } = usePage<SharedProps>().props;
    const label = appearance.panelName ?? appName;

    return (
        <span
            aria-hidden
            className="flex size-7 shrink-0 items-center justify-center overflow-hidden rounded-lg border border-line-strong bg-surface-2 text-[0.8125rem] font-semibold uppercase"
        >
            {appearance.favicon ? (
                <img src={appearance.favicon} alt="" className="size-full object-cover" />
            ) : (
                label.slice(0, 1)
            )}
        </span>
    );
}

function AccountMenu({
    name,
    email,
    locked,
    withTheme,
    withBell,
}: {
    name: string;
    email: string;
    locked: boolean;
    withTheme: boolean;
    withBell: boolean;
}) {
    const [theme, chooseTheme] = useTheme();
    const { auth } = usePage<SharedProps>().props;
    const logOut = () => router.post('/logout', {}, { onSuccess: () => auth && forgetDrafts(auth.id) });

    return (
        <DropdownMenu>
            <DropdownMenuTrigger
                aria-label={withBell ? undefined : 'Account'}
                className="tap relative flex items-center gap-2 rounded-[calc(var(--radius)*1.25)] py-1 pr-2 pl-1 text-sm text-fg hover:bg-hover aria-expanded:bg-hover max-[22rem]:justify-center max-[22rem]:px-0"
            >
                {withBell && (
                    <>
                        <span className="sr-only">Account</span>
                        <NotificationMark />
                    </>
                )}
                <Avatar name={name} />
                <span className="max-w-32 truncate max-sm:hidden">{name}</span>
                <Icon name="chevron" size={14} className="text-fg-muted max-sm:hidden" />
            </DropdownMenuTrigger>
            <DropdownMenuContent aria-label="Account" className="w-60">
                <div className="flex items-center gap-2.5 px-2.5 py-2">
                    <Avatar name={name} large />
                    <span className="min-w-0">
                        <span className="block truncate font-semibold">{name}</span>
                        <span className="block truncate text-xs text-fg-muted">{email}</span>
                    </span>
                </div>
                <DropdownMenuSeparator />
                {withBell && <NotificationMenuItem />}
                <DropdownMenuItem render={<Link href="/settings" onClick={(event) => unlockFirst(event, locked)} />}>
                    <Icon name="settings" className="text-fg-subtle group-data-highlighted:text-fg" />
                    Settings
                </DropdownMenuItem>
                <DropdownMenuItem render={<Link href="/appearance" onClick={(event) => unlockFirst(event, locked)} />}>
                    <Icon name="light" className="text-fg-subtle group-data-highlighted:text-fg" />
                    Appearance
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                {withTheme && (
                    <>
                        <MenuChoice label="Theme" value={theme} options={themeModes} onChange={chooseTheme} />
                        <DropdownMenuSeparator />
                    </>
                )}
                <DropdownMenuItem variant="destructive" onClick={logOut}>
                    <Icon name="logout" />
                    Log out
                </DropdownMenuItem>
            </DropdownMenuContent>
        </DropdownMenu>
    );
}

function Avatar({ name, large = false }: { name: string; large?: boolean }) {
    return (
        <span
            aria-hidden
            className={cn(
                'flex shrink-0 items-center justify-center rounded-full border border-line-strong bg-surface-2 font-semibold uppercase',
                large ? 'size-9 text-sm' : 'size-7 text-xs',
            )}
        >
            {name.slice(0, 1)}
        </span>
    );
}

function NavLink({
    href,
    active,
    locked,
    icon,
    children,
}: {
    href: string;
    active: boolean;
    locked: boolean;
    icon: ReactNode;
    children: ReactNode;
}) {
    return (
        <Link
            href={href}
            onClick={(event) => unlockFirst(event, locked)}
            aria-haspopup={locked ? 'dialog' : undefined}
            aria-current={active ? 'page' : undefined}
            className={cn(
                'flex min-h-8.5 pointer-coarse:min-h-11 items-center gap-2.5 rounded-[calc(var(--radius)*1.25)] px-2.5 py-1 text-sm/6 font-medium active:bg-surface-2 active:duration-(--motion-exit)',
                active
                    ? 'bg-surface-2 text-fg shadow-inner in-[aside:has([data-loading])]:bg-transparent in-[aside:has([data-loading])]:shadow-none'
                    : 'text-fg-muted hover:bg-hover hover:text-fg',
                // Chosen at once, before the page it leads to has answered; the entry of the open page steps back.
                'data-loading:bg-surface-2 data-loading:text-fg',
            )}
        >
            {icon}
            <span className="min-w-0 truncate">{children}</span>
            {locked && (
                <span className="ml-auto text-fg-subtle" title="Asks for your password first">
                    <Icon name="lock" size={12} />
                    <span className="sr-only">(locked)</span>
                </span>
            )}
        </Link>
    );
}
