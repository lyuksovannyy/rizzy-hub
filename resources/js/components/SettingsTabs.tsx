import { Link, usePage } from '@inertiajs/react';

import { tabActiveClass, tabClass, tabListClass } from '@/components/ui/base/tabs';
import { useTabStrip } from '@/lib/useTabStrip';
import { cn } from '@/lib/utils';
import { pathOf } from '@/lib/visit';

const tabs = [
    { href: '/settings', label: 'Your account' },
    { href: '/settings/sign-in', label: 'Sign-in' },
    { href: '/settings/accounts', label: 'Accounts' },
    { href: '/settings/notifications', label: 'Notifications' },
    { href: '/appearance', label: 'Appearance' },
];

export default function SettingsTabs() {
    const path = pathOf(usePage().url);
    const row = useTabStrip<HTMLElement>(path);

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
