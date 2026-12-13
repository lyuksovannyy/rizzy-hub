import { useEffect, useState } from 'react';

import Icon from '@/components/ui/Icon';
import { readAppearance, saveAppearance, watchSystemTheme } from '@/lib/appearance';
import type { ThemeMode } from '@/lib/appearance';

const order: ThemeMode[] = ['dark', 'light', 'system'];

export default function ThemeToggle() {
    const [theme, setTheme] = useState<ThemeMode>('dark');

    useEffect(() => {
        setTheme(readAppearance().theme);
        return watchSystemTheme();
    }, []);

    const next = order[(order.indexOf(theme) + 1) % order.length];

    return (
        <button
            type="button"
            title={`Theme: ${theme}. Switch to ${next}.`}
            aria-label={`Theme: ${theme}`}
            onClick={() => {
                saveAppearance({ ...readAppearance(), theme: next });
                setTheme(next);
            }}
            className="rounded-md p-2 text-fg-muted hover:bg-surface-2 hover:text-fg"
        >
            <Icon key={theme} name={theme} className="animate-pop" />
        </button>
    );
}
