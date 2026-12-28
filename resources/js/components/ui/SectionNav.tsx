import { Link, usePage } from '@inertiajs/react';

import { tabActiveClass, tabClass, tabListClass } from '@/components/ui/base/tabs';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import { useTabStrip } from '@/lib/useTabStrip';
import { cn } from '@/lib/utils';
import { pathOf } from '@/lib/visit';

export const sections = {
    containers: [
        { href: '/containers', label: 'Containers', icon: 'containers' },
        { href: '/images', label: 'Images', icon: 'images' },
        { href: '/volumes', label: 'Volumes', icon: 'volumes' },
    ],
    network: [
        { href: '/hosts', label: 'Hosts', icon: 'hosts' },
        { href: '/proxies', label: 'Proxies', icon: 'proxy' },
        { href: '/middlewares', label: 'Middlewares', icon: 'middlewares' },
        { href: '/domains', label: 'Public DNS', icon: 'domains' },
        { href: '/local-dns', label: 'Local DNS', icon: 'localDns' },
    ],
    backups: [
        { href: '/backups', label: 'Backups', icon: 'backups' },
        { href: '/s3', label: 'S3 storage', icon: 's3' },
    ],
} satisfies Record<string, { href: string; label: string; icon: IconName }[]>;

export type Section = keyof typeof sections;

/** Pages that share one sidebar entry, shown as tab pills that are real page links. */
export default function SectionNav({ section, label }: { section: Section; label: string }) {
    const path = pathOf(usePage().url);
    const row = useTabStrip<HTMLElement>(path);

    return (
        <nav aria-label={label} className={tabListClass} ref={row}>
            {sections[section].map((item) => {
                const active = path.startsWith(item.href);
                return (
                    <Link
                        key={item.href}
                        href={item.href}
                        aria-current={active ? 'page' : undefined}
                        className={cn(tabClass, active && tabActiveClass)}
                    >
                        <Icon name={item.icon} size={14} />
                        {item.label}
                    </Link>
                );
            })}
        </nav>
    );
}
