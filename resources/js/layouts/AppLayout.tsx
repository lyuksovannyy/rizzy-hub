import { Link, usePage } from '@inertiajs/react';
import { useEffect, useState } from 'react';
import type { ReactNode } from 'react';

import ConfirmHost from '@/components/ConfirmHost';
import Flash from '@/components/Flash';
import PanelChrome from '@/components/PanelChrome';
import PanelName from '@/components/PanelName';
import UnlockBadge from '@/components/UnlockBadge';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import ThemeToggle from '@/components/ui/ThemeToggle';
import type { SharedProps } from '@/types';

const nav: { href: string; label: string; icon: IconName }[] = [
    { href: '/', label: 'Start', icon: 'home' },
    { href: '/ai', label: 'AI', icon: 'ai' },
    { href: '/projects', label: 'Projects', icon: 'projects' },
    { href: '/containers', label: 'Containers', icon: 'containers' },
    { href: '/servers', label: 'Servers', icon: 'servers' },
    { href: '/proxies', label: 'Proxy', icon: 'proxy' },
    { href: '/local-dns', label: 'Local DNS', icon: 'localDns' },
    { href: '/s3', label: 'S3', icon: 's3' },
    { href: '/backups', label: 'Backups', icon: 'backups' },
    { href: '/domains', label: 'Domains', icon: 'domains' },
    { href: '/git', label: 'Git', icon: 'git' },
    { href: '/settings', label: 'Settings', icon: 'settings' },
];

function isActive(href: string, path: string): boolean {
    return href === '/' ? path === '/' : path.startsWith(href);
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
    const { auth, unlockedUntil, appearance } = usePage<SharedProps>().props;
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
        <div className={`min-h-screen lg:flex ${unlockedUntil ? 'border-t-2 border-warning' : ''}`}>
            <a href="#main" className="skip-link">
                Skip to content
            </a>
            <PanelChrome title={title} />
            <ConfirmHost />

            <aside
                className={`fixed inset-y-0 left-0 z-30 flex w-60 flex-col border-r border-line bg-surface transition-transform duration-[var(--motion-base)] ease-[var(--ease-out-soft)] lg:sticky lg:top-0 lg:h-screen lg:translate-x-0 ${navOpen ? 'translate-x-0' : '-translate-x-full'}`}
            >
                <div className="flex items-center gap-1 pr-2">
                    <Link href="/" className="min-w-0 flex-1 px-5 py-4 text-lg font-semibold tracking-tight">
                        <PanelName />
                    </Link>
                    <button
                        type="button"
                        aria-label="Close navigation"
                        onClick={() => setNavOpen(false)}
                        className="rounded-md p-2.5 text-fg-muted hover:bg-surface-2 hover:text-fg lg:hidden"
                    >
                        <Icon name="close" />
                    </button>
                </div>
                <nav className="flex-1 space-y-0.5 overflow-y-auto px-3 text-sm">
                    {nav.map((item) => (
                        <Link
                            key={item.href}
                            href={item.href}
                            aria-current={isActive(item.href, path) ? 'page' : undefined}
                            className={`flex items-center gap-3 rounded-lg px-3 py-2 ${
                                isActive(item.href, path)
                                    ? 'bg-surface-2 font-medium text-fg'
                                    : 'text-fg-muted hover:bg-surface-2/60 hover:text-fg'
                            }`}
                        >
                            <Icon name={item.icon} className={isActive(item.href, path) ? 'text-accent-ink' : ''} />
                            {item.label}
                            {!unlockedUntil && item.href !== '/' && (
                                <span className="ml-auto text-fg-subtle" title="Asks for your password first">
                                    <Icon name="lock" size={12} />
                                    <span className="sr-only">(locked)</span>
                                </span>
                            )}
                        </Link>
                    ))}
                </nav>
                <div className="flex items-center gap-1 border-t border-line px-3 py-3 text-sm">
                    <span className="min-w-0 flex-1 truncate px-2 text-fg-muted" title={auth?.name}>
                        {auth?.name}
                    </span>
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
                        className="rounded-md p-2.5 text-fg-muted hover:bg-surface-2 lg:hidden"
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
                    className={`mx-auto animate-enter space-y-6 px-4 py-6 focus:outline-none sm:px-6 lg:px-8 ${wide ? 'max-w-none' : 'max-w-6xl'}`}
                >
                    <Flash />
                    {children}
                </main>
            </div>
        </div>
    );
}
