import { Link, usePage } from '@inertiajs/react';
import { useEffect, useState } from 'react';
import type { ReactNode } from 'react';

import ConfirmHost from '@/components/ConfirmHost';
import Flash from '@/components/Flash';
import PanelChrome from '@/components/PanelChrome';
import PanelName from '@/components/PanelName';
import UnlockBadge from '@/components/UnlockBadge';
import Icon, { BrandIcon } from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import { sections } from '@/components/ui/SectionNav';
import ThemeToggle from '@/components/ui/ThemeToggle';
import type { SharedProps } from '@/types';

const nav: { href: string; label: string; icon: IconName; covers?: string[] }[] = [
    { href: '/', label: 'Home', icon: 'home' },
    { href: '/projects', label: 'Projects', icon: 'projects' },
    { href: '/containers', label: 'Containers', icon: 'containers' },
    { href: '/servers', label: 'Servers', icon: 'servers' },
    { href: '/proxies', label: 'Network', icon: 'domains', covers: sections.network.map((tab) => tab.href) },
    { href: '/backups', label: 'Backups', icon: 'backups', covers: sections.backups.map((tab) => tab.href) },
    { href: '/git', label: 'Git', icon: 'git' },
    { href: '/ai', label: 'AI', icon: 'ai' },
];

function isActive(href: string, path: string, covers: string[] = [href]): boolean {
    return href === '/' ? path === '/' : covers.some((prefix) => path.startsWith(prefix));
}

export default function AppLayout({
    title,
    children,
    wide = false,
}: {
    title?: string;
    children: ReactNode;
    wide?: boolean;
}) {
    const { auth, unlockedUntil, appearance, apps } = usePage<SharedProps>().props;
    const path = usePage().url.split('?')[0];
    const [navOpen, setNavOpen] = useState(false);

    useEffect(() => setNavOpen(false), [path]);

    useEffect(() => {
        if (!navOpen) {
            return;
        }

        const close = (event: KeyboardEvent) => event.key === 'Escape' && setNavOpen(false);
        window.addEventListener('keydown', close);

        return () => window.removeEventListener('keydown', close);
    }, [navOpen]);

    return (
        <div className={`min-h-screen lg:flex ${unlockedUntil ? 'border-t-[3px] border-privilege' : ''}`}>
            <a href="#main" className="skip-link">
                Skip to content
            </a>
            <PanelChrome title={title} />
            <ConfirmHost />

            <aside
                className={`fixed inset-y-0 left-0 z-30 flex w-60 flex-col border-r border-line bg-popover backdrop-blur-2xl transition-transform lg:bg-surface lg:backdrop-blur-none duration-[var(--motion-slow)] ease-[var(--ease-drawer)] lg:sticky lg:top-0 lg:h-screen lg:translate-x-0 ${navOpen ? 'translate-x-0' : '-translate-x-full'}`}
            >
                <div className="flex items-center gap-1 pr-2">
                    <Link href="/" className="min-w-0 flex-1 px-5 py-4 text-lg font-semibold tracking-tight">
                        <PanelName />
                    </Link>
                    <button
                        type="button"
                        aria-label="Close navigation"
                        onClick={() => setNavOpen(false)}
                        className="tap justify-center rounded-md p-2.5 text-fg-muted hover:bg-surface-2 hover:text-fg lg:hidden"
                    >
                        <Icon name="close" />
                    </button>
                </div>
                <nav className="flex-1 space-y-0.5 overflow-y-auto px-3 pb-3 text-sm">
                    {nav.map((item) => (
                        <NavLink
                            key={item.href}
                            href={item.href}
                            active={isActive(item.href, path, item.covers)}
                            locked={!unlockedUntil && item.href !== '/'}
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
                    <p className="px-3 pt-4 pb-1 text-xs font-medium text-fg-subtle">Apps</p>
                    <NavLink
                        href="/sso"
                        active={isActive('/sso', path)}
                        locked={!unlockedUntil}
                        icon={<Icon name="sso" className={isActive('/sso', path) ? 'text-accent-ink' : ''} />}
                    >
                        SSO
                    </NavLink>
                    {apps.map((app) => {
                        const href = `/apps/${app.key}`;
                        const active = isActive(href, path);
                        return (
                            <NavLink
                                key={app.key}
                                href={href}
                                active={active}
                                locked={!unlockedUntil}
                                icon={
                                    <BrandIcon
                                        name={app.key}
                                        className={`transition-[filter,opacity] duration-[var(--motion-fast)] ${active ? '' : 'opacity-70 grayscale'}`}
                                    />
                                }
                            >
                                {app.name}
                            </NavLink>
                        );
                    })}
                </nav>
                <div className="flex items-center gap-1 border-t border-line px-3 py-3 text-sm">
                    <span className="min-w-0 flex-1 truncate px-2 text-fg-muted" title={auth?.name}>
                        {auth?.name}
                    </span>
                    <Link
                        href="/settings"
                        title="Settings"
                        aria-current={isActive('/settings', path) ? 'page' : undefined}
                        className={`tap rounded-md p-2 hover:bg-surface-2 hover:text-fg ${isActive('/settings', path) ? 'text-accent-ink' : 'text-fg-muted'}`}
                    >
                        <Icon name="settings" />
                        <span className="sr-only">Settings</span>
                    </Link>
                    <ThemeToggle />
                    <Link
                        href="/logout"
                        method="post"
                        as="button"
                        title="Log out"
                        className="tap rounded-md p-2 text-fg-muted hover:bg-surface-2 hover:text-fg"
                    >
                        <Icon name="logout" />
                    </Link>
                </div>
            </aside>

            {navOpen && (
                <div
                    className="fixed inset-0 z-20 animate-fade bg-black/40 lg:hidden"
                    onClick={() => setNavOpen(false)}
                />
            )}

            <div className="min-w-0 flex-1">
                {/* Sticky, so whether full access is unlocked (and Lock now) never scrolls away. */}
                <div
                    className={`sticky top-0 z-10 flex items-center gap-3 px-4 py-2 backdrop-blur sm:px-6 lg:px-8 ${appearance.background ? 'bg-surface/50' : 'bg-bg/85'}`}
                >
                    <button
                        type="button"
                        aria-label="Open navigation"
                        onClick={() => setNavOpen(true)}
                        className="tap justify-center rounded-md p-2.5 text-fg-muted hover:bg-surface-2 lg:hidden"
                    >
                        <Icon name="menu" />
                    </button>
                    <div className="ml-auto">
                        <UnlockBadge />
                    </div>
                </div>
                <main
                    id="main"
                    tabIndex={-1}
                    className={`mx-auto space-y-6 px-4 py-6 focus:outline-none sm:px-6 lg:px-8 ${wide ? 'max-w-none' : 'max-w-6xl'}`}
                >
                    <Flash />
                    {children}
                </main>
            </div>
        </div>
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
            aria-current={active ? 'page' : undefined}
            className={`flex items-center gap-3 rounded-lg px-3 py-1.5 text-sm/6 transition-colors duration-[var(--motion-fast)] ${
                active ? 'bg-surface-2 font-semibold text-fg' : 'text-fg-muted hover:bg-surface hover:text-fg'
            }`}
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
