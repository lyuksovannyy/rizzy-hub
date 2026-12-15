import { router, usePage } from '@inertiajs/react';

import Icon from '@/components/ui/Icon';
import { applyAppearance } from '@/lib/appearance';
import type { ThemeMode } from '@/lib/appearance';
import type { SharedProps } from '@/types';

const order: ThemeMode[] = ['dark', 'light', 'system'];

export default function ThemeToggle() {
    const { appearance } = usePage<SharedProps>().props;
    const theme = appearance.theme;
    const next = order[(order.indexOf(theme) + 1) % order.length];

    return (
        <button
            type="button"
            title={`Theme: ${theme}. Switch to ${next}.`}
            aria-label={`Theme: ${theme}. Switch to ${next}.`}
            onClick={() => {
                applyAppearance({ ...appearance, theme: next });
                router.put('/appearance/theme', { theme: next }, { preserveScroll: true, preserveState: true });
            }}
            className="tap justify-center rounded-lg p-2 text-fg-muted hover:bg-hover hover:text-fg"
        >
            <Icon key={theme} name={theme} className="animate-pop" />
        </button>
    );
}
