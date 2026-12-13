// Mirrors src/support/colors.rs, which renders the first paint; this one drives the live
// preview on the Appearance page. Keep the two in step.

type Rgb = [number, number, number];

export const presets: Record<string, string> = {
    emerald: '#10b981',
    sky: '#0ea5e9',
    violet: '#7c3aed',
    rose: '#e11d48',
    amber: '#f59e0b',
    zinc: '#a1a1aa',
};

const white: Rgb = [1, 1, 1];
const inkDark: Rgb = [24 / 255, 24 / 255, 27 / 255];
const darkSurface: Rgb = [27 / 255, 27 / 255, 31 / 255];
const lightSurface: Rgb = [240 / 255, 240 / 255, 242 / 255];

const parse = (hex: string): Rgb | null =>
    /^#[0-9a-f]{6}$/i.test(hex) ? ([1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255) as Rgb) : null;

const toHex = (color: Rgb) =>
    `#${color
        .map((v) =>
            Math.round(Math.min(1, Math.max(0, v)) * 255)
                .toString(16)
                .padStart(2, '0'),
        )
        .join('')}`;

const mix = (a: Rgb, b: Rgb, amount: number) => a.map((v, i) => v + (b[i] - v) * amount) as Rgb;

function luminance([r, g, b]: Rgb): number {
    const linear = (c: number) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
    return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
}

export function contrast(a: Rgb, b: Rgb): number {
    const [la, lb] = [luminance(a), luminance(b)];
    return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

function readable(color: Rgb, surface: Rgb, toward: Rgb): Rgb {
    for (let i = 0; i < 40 && contrast(color, surface) < 4.5; i++) {
        color = mix(color, toward, 0.08);
    }
    return color;
}

export interface Accent {
    fill: string;
    label: string;
    inkDark: string;
    inkLight: string;
    /** Whether the chosen colour had to change to stay readable. */
    adjusted: boolean;
}

export function accentColors(accent: string): Accent {
    const hex = presets[accent] ?? accent;
    const base = parse(hex) ?? (parse(presets.emerald) as Rgb);

    let fill = base;
    let label: Rgb;
    for (;;) {
        if (contrast(fill, inkDark) >= 4.5) {
            label = inkDark;
            break;
        }
        if (contrast(fill, white) >= 4.5) {
            label = white;
            break;
        }
        fill = mix(fill, [0, 0, 0], 0.06);
    }

    const result = {
        fill: toHex(fill),
        label: toHex(label),
        inkDark: toHex(readable(base, darkSurface, white)),
        inkLight: toHex(readable(base, lightSurface, [0, 0, 0])),
    };

    return { ...result, adjusted: [result.fill, result.inkDark, result.inkLight].some((c) => c !== hex.toLowerCase()) };
}
