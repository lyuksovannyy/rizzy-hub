/**
 * Writes resources/js/components/ui/brands.ts from the logos of runeicons-react:
 *
 *     node scripts/brands.mjs
 *
 * The package holds over a thousand in one 5 MB module; the panel needs a few dozen, and
 * needs them to stand at 16px, in both themes, many times on one page.
 */
import { readFileSync, writeFileSync } from 'node:fs';

import { BRANDS } from 'runeicons-react/brands';

const target = new URL('../resources/js/components/ui/brands.ts', import.meta.url);

const names = `
    grafana authentik postgresql mysql mariadb mongodb redis valkey docker podman
    traefik github gitlab gitea prometheus cloudflare rabbitmq elasticsearch sqlite
    wordpress ghost plex raspberry-pi influxdb clickhouse python laravel syncthing
    supabase openai ollama telegram discord bitwarden
`
    .trim()
    .split(/\s+/);

/** Logos that are a symbol beside a word: which of their shapes are the symbol, and the box around it. */
const symbols = {
    mariadb: { shapes: [0], viewBox: '0 -4.5 30 30' },
    mongodb: { shapes: [0], viewBox: '-68.5 0 257 257' },
    valkey: { shapes: [0], viewBox: '2.4 6 52.2 52.2' },
    sqlite: { shapes: [0, 2, 9, 10], viewBox: '-2 0 45.5 45.5' },
    ghost: { shapes: [1, 2, 3, 4, 5], viewBox: '0 37 85 85' },
    clickhouse: { shapes: [0, 1, 2, 3, 4, 5], viewBox: '0 -1.5 31 31' },
    // Not a word, but the package's box shows only a corner of it.
    prometheus: { viewBox: '0 0 113.334 113.334' },
};

/** Marks of one dark or white ink, which take the colour of the text so they show in both themes. */
const inked = ['mariadb', 'mongodb', 'traefik', 'github', 'ghost', 'laravel', 'openai', 'ollama'];

function clean(slug, markup) {
    const classes = [...markup.matchAll(/\.([\w-]+)\s*\{([^}]*)\}/g)];
    let svg = markup
        // A <style> in the page would paint every other icon too.
        .replaceAll(/<style>[\s\S]*?<\/style>/g, '')
        .replaceAll(/<(title|metadata|sodipodi:namedview)\b[\s\S]*?<\/\1>/g, '')
        .replaceAll(/<sodipodi:[^>]*\/>/g, '')
        .replaceAll(/\s(inkscape|sodipodi):[\w-]+="[^"]*"/g, '');
    for (const [, name, style] of classes) {
        svg = svg.replaceAll(`class="${name}"`, `style="${style.replaceAll(/\s+/g, '')}"`);
    }
    const keep = symbols[slug]?.shapes;
    if (keep) {
        let at = 0;
        svg = svg.replaceAll(/<(path|polygon|rect)\b[^>]*?(\/>|>\s*<\/\1>)/g, (shape) =>
            keep.includes(at++) ? shape : '',
        );
    }
    if (inked.includes(slug)) {
        svg = svg.replaceAll(/fill="(#[0-9a-fA-F]{3,6}|white)"/g, 'fill="currentColor"');
        if (!svg.includes('currentColor')) svg = `<g fill="currentColor">${svg.replace(' fill="none"', '')}</g>`;
    }
    // Ids are kept only where something refers to them, and made unique per use by ui/Icon.
    svg = svg.replaceAll(/\sid="([^"]*)"/g, (_, id) => (svg.includes(`#${id}`) ? ` id="${id}"` : ''));
    svg = svg.replaceAll(`"${slug}--`, '"ID-').replaceAll(`#${slug}--`, '#ID-');
    svg = svg
        .replaceAll(/\s+/g, ' ')
        .replaceAll(/> </g, '><')
        .replaceAll(/\s+\/>/g, '/>')
        .trim();
    while (/<(g|defs)\b[^>]*><\/\1>/.test(svg)) svg = svg.replaceAll(/<(g|defs)\b[^>]*><\/\1>/g, '');
    return svg;
}

const entries = names.map((slug) => {
    const brand = BRANDS.find((one) => one.slug === slug);
    if (brand?.tier !== 'permissive') throw new Error(`${slug} has no logo with a permissive licence`);
    return [slug, brand.name, symbols[slug]?.viewBox ?? brand.viewBox, clean(slug, brand.markup)];
});

// The package has no Forgejo; the mark in the file stays as it is.
const [, box, markup] = /forgejo: \{[\s\S]*?viewBox: '([^']*)',\s*markup:\s*'([^']*)'/.exec(
    readFileSync(target, 'utf8'),
);
entries.push(['forgejo', 'Forgejo', box, markup.replaceAll('forgejo--', 'ID-')]);

const key = (slug) => (/^\w+$/.test(slug) ? slug : `'${slug}'`);
writeFileSync(
    target,
    `/**
 * Product logos, written by scripts/brands.mjs from runeicons-react; edit that, not this.
 * Only logos the package marks as permissively licensed. "ID-" is replaced per use, because
 * one page draws the same logo many times. Loaded when the first one is drawn.
 */
export const brands: Record<string, { label: string; viewBox: string; markup: string }> = {
${entries
    .map(
        ([slug, label, viewBox, svg]) =>
            `${key(slug)}: { label: '${label}', viewBox: '${viewBox}', markup: '${svg}' },`,
    )
    .join('\n')}
};
`,
);
