import { router, usePage } from '@inertiajs/react';
import { useEffect } from 'react';

import Icon from '@/components/ui/Icon';
import { applyAppearance } from '@/lib/appearance';
import type { ThemeMode } from '@/lib/appearance';
import type { SharedProps } from '@/types';

const order: ThemeMode[] = ['dark', 'light', 'system'];

// Pages mount their own layout, so the toggle remounts on every visit; module state keeps the pop for real switches only.
let shownTheme: ThemeMode | undefined;

export default function ThemeToggle() {
    const { appearance } = usePage<SharedProps>().props;
    const theme = appearance.theme;
    const next = order[(order.indexOf(theme) + 1) % order.length];
    const changed = shownTheme !== undefined && shownTheme !== theme;

    useEffect(() => {
        shownTheme = theme;
    }, [theme]);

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
            <Icon key={theme} name={theme} className={changed ? 'animate-pop' : undefined} />
        </button>
    );
}
