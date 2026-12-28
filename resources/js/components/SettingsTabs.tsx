import { Link, usePage } from '@inertiajs/react';

import { tabActiveClass, tabClass, tabListClass } from '@/components/ui/base/tabs';
import { useTabStrip } from '@/lib/useTabStrip';
import { cn } from '@/lib/utils';
import { pathOf } from '@/lib/visit';

/** The pages of Settings; the breadcrumb names the open one too. */
export const settingsTabs = [
    { href: '/settings', label: 'Your account' },
    { href: '/settings/accounts', label: 'Accounts and sign-in' },
    { href: '/git', label: 'Git accounts' },
    { href: '/appearance', label: 'Appearance' },
    { href: '/settings/maintenance', label: 'Maintenance' },
];

export default function SettingsTabs() {
    const path = pathOf(usePage().url);
    const row = useTabStrip<HTMLElement>(path);

    return (
        <nav aria-label="Settings sections" className={tabListClass} ref={row}>
            {settingsTabs.map((tab) => (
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
