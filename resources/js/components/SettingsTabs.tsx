import { Link, usePage } from '@inertiajs/react';

const tabs = [
    { href: '/settings', label: 'Account' },
    { href: '/appearance', label: 'Appearance' },
];

export default function SettingsTabs() {
    const path = usePage().url.split('?')[0];

    return (
        <nav className="flex gap-1 border-b border-line">
            {tabs.map((tab) => (
                <Link
                    key={tab.href}
                    href={tab.href}
                    className={`tap -mb-px border-b-2 px-3 py-2 text-sm ${
                        path === tab.href
                            ? 'border-accent-ink font-medium text-fg'
                            : 'border-transparent text-fg-muted hover:text-fg'
                    }`}
                >
                    {tab.label}
                </Link>
            ))}
        </nav>
    );
}
