import { Link, usePage } from '@inertiajs/react';

import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';

export const sections = {
    network: [
        { href: '/proxies', label: 'Proxy', icon: 'proxy' },
        { href: '/domains', label: 'Domains', icon: 'domains' },
        { href: '/local-dns', label: 'Local DNS', icon: 'localDns' },
    ],
    backups: [
        { href: '/backups', label: 'Backups', icon: 'backups' },
        { href: '/s3', label: 'S3 storage', icon: 's3' },
    ],
} satisfies Record<string, { href: string; label: string; icon: IconName }[]>;

export type Section = keyof typeof sections;

/** Pages that share one sidebar entry, shown as a row of tabs that are real page links. */
export default function SectionNav({ section, label }: { section: Section; label: string }) {
    const path = usePage().url.split('?')[0];

    return (
        <nav
            aria-label={label}
            className="flex gap-1 overflow-x-auto border-b border-line max-sm:[mask-image:linear-gradient(to_right,#000_calc(100%-1.5rem),transparent)]"
        >
            {sections[section].map((item) => {
                const active = path.startsWith(item.href);
                return (
                    <Link
                        key={item.href}
                        href={item.href}
                        aria-current={active ? 'page' : undefined}
                        className={`-mb-px flex shrink-0 items-center gap-2 border-b-2 px-3 py-2.5 text-sm focus-visible:outline-offset-[-2px] transition-colors duration-[var(--motion-fast)] ${
                            active
                                ? 'border-accent-ink font-medium text-fg'
                                : 'border-transparent text-fg-muted hover:text-fg'
                        }`}
                    >
                        <Icon name={item.icon} size={14} />
                        {item.label}
                    </Link>
                );
            })}
        </nav>
    );
}
