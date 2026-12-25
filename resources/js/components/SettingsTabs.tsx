import { Link, usePage } from '@inertiajs/react';
import { useEffect, useRef } from 'react';

import { tabActiveClass, tabClass, tabListClass } from '@/components/ui/base/tabs';
import { cn } from '@/lib/utils';

const tabs = [
    { href: '/settings', label: 'Your account' },
    { href: '/settings/sign-in', label: 'Sign-in' },
    { href: '/settings/accounts', label: 'Accounts' },
    { href: '/settings/notifications', label: 'Notifications' },
    { href: '/appearance', label: 'Appearance' },
];

export default function SettingsTabs() {
    const path = usePage().url.split('?')[0];
    const row = useRef<HTMLElement>(null);

    // On a phone the row scrolls, and the open tab may be past its end. Not `scrollIntoView`, which
    // would move the page as well.
    useEffect(() => {
        const open = row.current?.querySelector('[aria-current="page"]')?.getBoundingClientRect();
        if (!row.current || !open) return;
        const { left, width } = row.current.getBoundingClientRect();
        row.current.scrollLeft += open.left + open.width / 2 - (left + width / 2);
    }, [path]);

    return (
        <nav aria-label="Settings sections" className={tabListClass} ref={row}>
            {tabs.map((tab) => (
                <Link
                    key={tab.href}
                    href={tab.href}
                    aria-current={path === tab.href ? 'page' : undefined}
                    className={cn(tabClass, path === tab.href && tabActiveClass)}
                >
                    {tab.label}
                </Link>
            ))}
        </nav>
    );
}
