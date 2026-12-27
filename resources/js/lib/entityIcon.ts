import { isIconName } from '@/components/ui/Icon';
import type { EntityColor } from '@/types/look';

/** An icon a person chose. Whether one of that name exists is for whoever draws it to find out. */
export type ParsedIcon =
    | { kind: 'hub' | 'brand'; name: string }
    | { kind: 'image'; src: string }
    | { kind: 'repo' | 'container'; path: string };

const unprintable = /\p{Cc}/u;

function isLink(value: string): boolean {
    // A parser takes line breaks out and escapes spaces instead of refusing them.
    if (/[\p{Cc}\p{White_Space}]/u.test(value) || !URL.canParse(value)) return false;
    const { username, password } = new URL(value);
    return !username && !password;
}

function isFile(path: string): boolean {
    const parts = path.split('/');
    return !unprintable.test(path) && !['', '.'].includes(parts.at(-1)!) && !parts.includes('..');
}

/**
 * Reads an icon as a form or a label holds it: `servers`, `brand:redis`, a link, `repo:assets/icon.png`
 * or `container:/data/icon.png`. Null for any other shape. The twin of `src/support/icons.rs`; both
 * are tested with `tests/fixtures/icons.json`. Only a container's icon may be a file.
 */
export function parseIcon(value: string): ParsedIcon | null {
    // `$` alone would let a line break at the end through.
    if (unprintable.test(value)) return null;
    if (/^https?:\/\//.test(value)) return isLink(value) ? { kind: 'image', src: value } : null;
    if (/^brand:[a-z0-9-]{1,40}$/.test(value)) return { kind: 'brand', name: value.slice('brand:'.length) };
    if (/^[a-zA-Z][a-zA-Z0-9]{0,39}$/.test(value)) return { kind: 'hub', name: value };

    const [, kind, path] = /^(repo|container):(.*)$/.exec(value) ?? [];
    if (!kind || path.startsWith('/') !== (kind === 'container') || !isFile(path)) return null;
    return { kind: kind as 'repo' | 'container', path };
}

/**
 * What to try to draw for a value the hub sent. Besides `parseIcon`'s forms that is an icon file the
 * hub keeps, and what Homepage's labels hold (`grafana.png`, `si-grafana`, `mdi-home`) or a bare name
 * that is none of the hub's icons (`grafana`), tried as a brand. A file the hub couldn't read yet draws nothing. Null means the fallback.
 */
export function drawableIcon(value: string | null | undefined): Exclude<ParsedIcon, { path: string }> | null {
    if (!value) return null;
    if (value.startsWith('/container-icons/')) return { kind: 'image', src: value };

    const icon = parseIcon(value);
    if (icon && 'path' in icon) return null;
    if (icon && (icon.kind !== 'hub' || isIconName(icon.name))) return icon;

    const brand = value
        .toLowerCase()
        .replace(/\.(png|svg|webp|jpe?g|gif|ico)$/, '')
        .replace(/^(si|mdi)-/, '');
    return /^[a-z0-9-]{1,40}$/.test(brand) ? { kind: 'brand', name: brand } : null;
}

/** A person's own colour as text; also the colour of the icon before it. */
export const colorClass: Record<EntityColor, string> = {
    slate: 'text-hue-slate',
    lime: 'text-hue-lime',
    green: 'text-hue-green',
    teal: 'text-hue-teal',
    blue: 'text-hue-blue',
    violet: 'text-hue-violet',
    pink: 'text-hue-pink',
};
