import { readFileSync } from 'node:fs';

import { expect, test } from 'vite-plus/test';

import { contrast } from '@/lib/colors';
import { colorClass } from '@/lib/entityIcon';
import { entityColors } from '@/types/look';

type Rgb = [number, number, number];

const css = readFileSync('resources/css/app.css', 'utf8');
const light = css.slice(css.indexOf("[data-theme='light']"), css.indexOf('@theme inline'));
const dark = css.slice(css.indexOf("[data-theme='dark']"), css.indexOf("[data-theme='light']"));

const read = (from: string, pattern: string) => {
    const found = new RegExp(pattern).exec(from);
    if (!found) throw new Error(`app.css has no ${pattern}`);
    return found[1];
};
const hex = (theme: string, token: string) =>
    [0, 2, 4].map((at) => parseInt(read(theme, `--${token}: #([0-9a-f]{6})`).slice(at, at + 2), 16) / 255) as Rgb;
/** The text colour laid thinly over what is below it, as the surface tokens do. */
const over = (theme: string, token: string, below: Rgb) => {
    const share = Number(read(theme, `--${token}: color-mix\\(in oklab, var\\(--fg\\) (\\d+)%`)) / 100;
    return hex(theme, 'fg').map((channel, i) => channel * share + below[i] * (1 - share)) as Rgb;
};

/** Where a colour lies in OKLab, in which equal steps look about equally big. */
function oklab(color: Rgb): Rgb {
    const [r, g, b] = color.map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
    const [l, m, s] = [
        0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b,
        0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b,
        0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b,
    ].map(Math.cbrt);
    return [
        0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
    ];
}
const distance = (a: Rgb, b: Rgb) => Math.hypot(...oklab(a).map((value, i) => value - oklab(b)[i]));

const themes = [
    ['dark', dark, 0.1],
    ['light', light, 0.07],
] as const;

test.each(themes)('a name in every colour reads on the %s theme', (_, theme) => {
    const panel = hex(theme, 'panel');
    const card = over(theme, 'surface', panel);
    const surfaces = { page: hex(theme, 'bg'), panel, card, row: over(theme, 'hover', card) };

    for (const color of entityColors) {
        for (const [name, surface] of Object.entries(surfaces)) {
            const ratio = contrast(hex(theme, `hue-${color}`), surface);
            expect(ratio, `${color} on a ${name}`).toBeGreaterThanOrEqual(4.5);
        }
        expect(css).toContain(`--color-hue-${color}: var(--hue-${color});`);
        expect(colorClass[color]).toBe(`text-hue-${color}`);
    }
});

// Down is orange so that it can't be taken for Unhealthy, whose icon it shares.
test('the icon of Down is orange, and seen, on the light theme', () => {
    const [icon, danger] = [hex(light, 'warning-icon'), hex(light, 'danger')];
    const panel = hex(light, 'panel');
    const card = over(light, 'surface', panel);
    const badge = hex(light, 'warning').map((channel, i) => channel * 0.12 + card[i] * 0.88) as Rgb;

    for (const surface of [hex(light, 'bg'), panel, card, over(light, 'hover', card), badge]) {
        expect(contrast(icon, surface)).toBeGreaterThanOrEqual(3);
    }
    expect(distance(icon, danger)).toBeGreaterThan(0.12);
    expect(css).toContain('--color-warning-icon: var(--warning-icon);');
});

// Dark ink leaves less room between hues, so the light theme's steps are smaller.
test.each(themes)('no two colours, and none and plain text, look alike on the %s theme', (_, theme, least) => {
    const colors = entityColors.map((color) => [color, hex(theme, `hue-${color}`)] as const);
    const plain = ['plain text', hex(theme, 'fg')] as const;

    for (const [at, [name, color]] of colors.entries()) {
        for (const [other, beside] of [...colors.slice(at + 1), plain]) {
            expect(distance(color, beside), `${name} and ${other}`).toBeGreaterThanOrEqual(least);
        }
    }
});
