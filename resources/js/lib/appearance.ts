export type ThemeMode = 'dark' | 'light' | 'system';

export const accentPresets = ['emerald', 'sky', 'violet', 'rose', 'amber', 'zinc'] as const;
export type AccentPreset = (typeof accentPresets)[number];

/** Everything the panel's look depends on. Each field maps to one token in app.css. */
export interface Appearance {
    theme: ThemeMode;
    /** A preset name or a #rrggbb colour. */
    accent: AccentPreset | `#${string}`;
}

export const defaultAppearance: Appearance = { theme: 'dark', accent: 'emerald' };

const storageKey = 'rizzy.appearance';
export const appearanceEvent = 'rizzy:appearance';

export function readAppearance(): Appearance {
    try {
        const stored = JSON.parse(localStorage.getItem(storageKey) ?? '{}') as Partial<Appearance>;
        return { ...defaultAppearance, ...stored };
    } catch {
        return defaultAppearance;
    }
}

export function resolvedTheme(theme: ThemeMode): 'dark' | 'light' {
    if (theme !== 'system') {
        return theme;
    }
    return matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
}

/** Readable text on top of an accent fill: dark on light colours, white on dark ones. */
function contrastFor(hex: string): string {
    const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
    return 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.6 ? '#18181b' : '#ffffff';
}

export function applyAppearance(appearance: Appearance): void {
    const root = document.documentElement;
    root.dataset.theme = resolvedTheme(appearance.theme);

    if (appearance.accent.startsWith('#')) {
        delete root.dataset.accent;
        root.style.setProperty('--accent', appearance.accent);
        root.style.setProperty('--accent-contrast', contrastFor(appearance.accent));
    } else {
        root.dataset.accent = appearance.accent;
        root.style.removeProperty('--accent');
        root.style.removeProperty('--accent-contrast');
    }

    window.dispatchEvent(new CustomEvent(appearanceEvent));
}

export function saveAppearance(appearance: Appearance): void {
    localStorage.setItem(storageKey, JSON.stringify(appearance));
    applyAppearance(appearance);
}

export function watchSystemTheme(): () => void {
    const query = matchMedia('(prefers-color-scheme: light)');
    const onChange = () => {
        const current = readAppearance();
        if (current.theme === 'system') {
            applyAppearance(current);
        }
    };
    query.addEventListener('change', onChange);
    return () => query.removeEventListener('change', onChange);
}
