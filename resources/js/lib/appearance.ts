import type { SharedAppearance } from '@/types';

export type ThemeMode = SharedAppearance['theme'];

export const accentPresets = ['emerald', 'sky', 'violet', 'rose', 'amber', 'zinc'] as const;
export const radii = ['none', 'small', 'medium', 'large'] as const;
export const iconStyles = ['normal', 'duotone', 'fill', 'pixelated'] as const;

// Mirrors RADII and FONTS in src/models/appearance.rs, which renders the first paint.
const radiusValues: Record<SharedAppearance['radius'], string> = {
    none: '0rem',
    small: '0.375rem',
    medium: '0.625rem',
    large: '1rem',
};
export const fontStacks: Record<string, string> = {
    system: 'ui-sans-serif, system-ui, sans-serif',
    rounded: "ui-rounded, 'SF Pro Rounded', 'Nunito', system-ui, sans-serif",
    serif: "ui-serif, Georgia, 'Times New Roman', serif",
    mono: "ui-monospace, 'JetBrains Mono', SFMono-Regular, Menlo, monospace",
};

export const appearanceEvent = 'rizzy:appearance';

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

/** Puts an appearance on <html>. Pages call it with the saved one; the editor with a preview. */
export function applyAppearance(appearance: SharedAppearance): void {
    const root = document.documentElement;
    root.dataset.theme = resolvedTheme(appearance.theme);
    root.dataset.icons = appearance.iconStyle;

    if (appearance.accent.startsWith('#')) {
        root.dataset.accent = 'custom';
        root.style.setProperty('--accent', appearance.accent);
        root.style.setProperty('--accent-contrast', contrastFor(appearance.accent));
    } else {
        root.dataset.accent = appearance.accent;
        root.style.removeProperty('--accent');
        root.style.removeProperty('--accent-contrast');
    }
    root.style.setProperty('--radius', radiusValues[appearance.radius] ?? radiusValues.medium);
    root.style.setProperty(
        '--font-body',
        fontStacks[appearance.font] ?? `'${appearance.font}', ui-sans-serif, system-ui, sans-serif`,
    );

    window.dispatchEvent(new CustomEvent(appearanceEvent));
}

export function onSystemThemeChange(callback: () => void): () => void {
    const query = matchMedia('(prefers-color-scheme: light)');
    query.addEventListener('change', callback);
    return () => query.removeEventListener('change', callback);
}
