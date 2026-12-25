import { Link, usePage } from '@inertiajs/react';
import { useEffect, useRef } from 'react';

import { tabActiveClass, tabClass, tabListClass } from '@/components/ui/base/tabs';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

export const sections = {
    containers: [
        { href: '/containers', label: 'Containers', icon: 'containers' },
        { href: '/images', label: 'Images', icon: 'images' },
        { href: '/volumes', label: 'Volumes', icon: 'volumes' },
    ],
    network: [
        { href: '/hosts', label: 'Hosts', icon: 'hosts' },
        { href: '/proxies', label: 'Proxies', icon: 'proxy' },
        { href: '/domains', label: 'Domains', icon: 'domains' },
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
