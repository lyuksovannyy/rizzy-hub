import { router, usePage } from '@inertiajs/react';
import { useEffect } from 'react';

import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
} from '@/components/ui/base/dropdown-menu';
import Icon from '@/components/ui/Icon';
import { applyAppearance } from '@/lib/appearance';
import type { ThemeMode } from '@/lib/appearance';
import type { SharedProps } from '@/types';

export const themeModes: { value: ThemeMode; label: string }[] = [
    { value: 'dark', label: 'Dark' },
    { value: 'light', label: 'Light' },
    { value: 'system', label: 'System' },
];

/** The theme everyone on this hub sees, and a way to change it at once. */
export function useTheme(): [ThemeMode, (next: ThemeMode) => void] {
    const { appearance } = usePage<SharedProps>().props;
    const { theme } = appearance;
    const choose = (next: ThemeMode) => {
        if (next !== theme) {
            applyAppearance({ ...appearance, theme: next });
            router.put('/appearance/theme', { theme: next }, { preserveScroll: true, preserveState: true });
        }
    };

    return [theme, choose];
}

// Pages mount their own layout, so the button remounts on every visit; module state keeps the pop for real switches only.
let shownTheme: ThemeMode | undefined;

/** A bare icon button, like the bell beside it, that opens Dark, Light and System. */
export default function ThemeToggle() {
    const [theme, choose] = useTheme();
    const changed = shownTheme !== undefined && shownTheme !== theme;

    useEffect(() => {
        shownTheme = theme;
    }, [theme]);

    return (
        <DropdownMenu>
            <DropdownMenuTrigger
                title="Theme"
                aria-label={`Theme: ${theme}`}
                className="tap justify-center rounded-lg p-2 text-fg-muted hover:text-fg aria-expanded:text-fg"
            >
                <Icon key={theme} name={theme} className={changed ? 'animate-pop' : undefined} />
            </DropdownMenuTrigger>
            <DropdownMenuContent aria-label="Theme" className="w-40">
                {themeModes.map((mode) => (
                    <DropdownMenuItem key={mode.value} onClick={() => choose(mode.value)}>
                        <Icon name={mode.value} className="text-fg-subtle group-data-highlighted:text-fg" />
                        <span className="flex-1">{mode.label}</span>
                        {mode.value === theme && <Icon name="check" size={14} className="text-fg-muted" />}
                    </DropdownMenuItem>
                ))}
            </DropdownMenuContent>
        </DropdownMenu>
    );
}
