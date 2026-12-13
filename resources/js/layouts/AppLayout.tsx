import { Head, Link, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import Flash from '@/components/Flash';
import UnlockBadge from '@/components/UnlockBadge';
import type { SharedProps } from '@/types';

const nav = [
    { href: '/', label: 'Start' },
    { href: '/ai', label: 'AI' },
    { href: '/projects', label: 'Projects' },
    { href: '/containers', label: 'Containers' },
    { href: '/servers', label: 'Servers' },
    { href: '/proxies', label: 'Proxy' },
    { href: '/local-dns', label: 'Local DNS' },
    { href: '/s3', label: 'S3' },
    { href: '/backups', label: 'Backups' },
    { href: '/domains', label: 'Domains' },
    { href: '/git', label: 'Git' },
    { href: '/settings', label: 'Settings' },
];

export default function AppLayout({
    title,
    children,
    wide = false,
}: {
    title?: string;
    children: ReactNode;
    wide?: boolean;
}) {
    const { auth, unlockedUntil } = usePage<SharedProps>().props;
    const path = usePage().url.split('?')[0];

    return (
        <div className={`min-h-screen ${unlockedUntil ? 'border-t-2 border-amber-500' : ''}`}>
            <Head title={title} />
            <header className="border-b border-zinc-900">
                <div className={`mx-auto flex items-center gap-6 px-4 py-3 ${wide ? 'max-w-none' : 'max-w-6xl'}`}>
                    <Link href="/" className="font-semibold tracking-tight">
                        rizzy<span className="text-emerald-400">hub</span>
                    </Link>
                    <nav className="flex gap-1 text-sm">
                        {nav.map((item) => (
                            <Link
                                key={item.href}
                                href={item.href}
                                className={`rounded-md px-3 py-1.5 ${
                                    (item.href === '/' ? path === '/' : path.startsWith(item.href))
                                        ? 'bg-zinc-800 text-white'
                                        : 'text-zinc-400 hover:text-white'
                                }`}
                            >
                                {item.label}
                            </Link>
                        ))}
                    </nav>
                    <div className="ml-auto flex items-center gap-3 text-sm">
                        <UnlockBadge />
                        {auth && <span className="hidden text-zinc-500 md:inline">{auth.name}</span>}
                        <Link href="/logout" method="post" as="button" className="text-zinc-500 hover:text-white">
                            Log out
                        </Link>
                    </div>
                </div>
            </header>
            <main className={`mx-auto space-y-6 px-4 py-6 ${wide ? 'max-w-none' : 'max-w-6xl'}`}>
                <Flash />
                {children}
            </main>
        </div>
    );
}
