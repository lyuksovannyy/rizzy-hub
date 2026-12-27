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

function hsl(hue: number, saturation: number, lightness: number): Rgb {
    const reach = saturation * Math.min(lightness, 1 - lightness);
    return [0, 8, 4].map((n) => {
        const k = (n + hue / 30) % 12;
        return lightness - reach * Math.max(-1, Math.min(k - 3, 9 - k, 1));
    }) as Rgb;
}

test.each([
    ['dark', dark],
    ['light', light],
])('a name in every colour reads on the %s theme', (_, theme) => {
    const lightness = Number(read(theme, '--tag-ink-l: (\\d+)%')) / 100;
    const panel = hex(theme, 'panel');
    const card = over(theme, 'surface', panel);
    const surfaces = { page: hex(theme, 'bg'), panel, card, row: over(theme, 'hover', card) };

    for (const color of entityColors) {
        const [hue, saturation] = [
            Number(read(css, `    --hue-${color}: (\\d+);`)),
            Number(read(css, `--color-hue-${color}: hsl\\(var\\(--hue-${color}\\) (\\d+)% var\\(--tag-ink-l\\)\\)`)) /
                100,
        ];
        for (const [name, surface] of Object.entries(surfaces)) {
            const ratio = contrast(hsl(hue, saturation, lightness), surface);
            expect(ratio, `${color} on a ${name}`).toBeGreaterThanOrEqual(4.5);
        }
        expect(colorClass[color]).toBe(`text-hue-${color}`);
    }
});
