import { accentColors } from '@/lib/colors';
import type { SharedAppearance } from '@/types';

export type ThemeMode = SharedAppearance['theme'];

export const radii = ['none', 'small', 'medium', 'large'] as const;
export const iconStyles = ['normal', 'duotone', 'fill', 'pixelated'] as const;

// Mirrors RADII and FONTS in src/models/appearance.rs, which renders the first paint.
const radiusValues: Record<SharedAppearance['radius'], string> = {
    none: '0rem',
    small: '0.375rem',
    medium: '0.5rem',
    large: '1rem',
};
export const fontStacks: Record<string, string> = {
    geist: "'Geist Variable', ui-sans-serif, system-ui, sans-serif",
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

/** Puts an appearance on <html>. Pages call it with the saved one; the editor with a preview. */
export function applyAppearance(appearance: SharedAppearance): void {
    const root = document.documentElement;
    const theme = resolvedTheme(appearance.theme);
    if (root.dataset.theme !== theme) {
        // The whole page changes at once: nothing that fades on hover may lag behind.
        root.dataset.themeSwitching = '';
        requestAnimationFrame(() => requestAnimationFrame(() => delete root.dataset.themeSwitching));
    }
    root.dataset.theme = theme;
    root.dataset.icons = appearance.iconStyle;

    const accent = accentColors(appearance.accent);
    root.style.setProperty('--accent', accent.fill);
    root.style.setProperty('--accent-contrast', accent.label);
    root.style.setProperty('--accent-ink-dark', accent.inkDark);
    root.style.setProperty('--accent-ink-light', accent.inkLight);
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
