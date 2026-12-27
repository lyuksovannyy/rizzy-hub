import type { KnownTag } from '@/types/inventories';

const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

export const hasTag = (tags: string[], tag: string) => tags.some((other) => same(other, tag));

/**
 * The tags typing has finished and what is still being typed. A comma ends one anywhere, a space only at the
 * end: a space inside came with a pasted tag, and tags may contain them.
 */
export function finishedTags(text: string): { tags: string[]; rest: string } {
    const parts = text.split(/[,\n]/);
    const last = parts.pop() ?? '';
    if (/\S\s$/.test(last)) return { tags: [...parts, last], rest: '' };
    return { tags: parts, rest: last.trimStart() };
}

/**
 * `tags` with these added at the end: trimmed, none twice whatever the capitals, and spelled as other
 * projects spell them. What no longer fits is left out.
 */
export function withTags(
    tags: string[],
    added: string[],
    { known, max, longest }: { known: KnownTag[]; max: number; longest: number },
): string[] {
    const all = [...tags];
    for (const typed of added) {
        const text = Array.from(typed.trim()).slice(0, longest).join('').trim();
        if (!text || hasTag(all, text) || all.length >= max) continue;
        all.push(known.find(({ tag }) => same(tag, text))?.tag ?? text);
    }
    return all;
}

/** The tags in use that hold what is typed. */
export const matchingTags = (known: KnownTag[], typed: string) =>
    known.filter(({ tag }) => tag.toLowerCase().includes(typed.trim().toLowerCase()));
