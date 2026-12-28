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
 * What a box that reads `typed` reads once `pasted` took the place of what is selected in it. Several tags
 * pasted after a word leave that word a tag of its own.
 */
export function pastedInto(typed: string, pasted: string, start: number | null, end: number | null) {
    const before = typed.slice(0, start ?? typed.length);
    const after = typed.slice(end ?? typed.length);
    const isSeveral = pasted.split(/[,\n]/).filter((tag) => tag.trim()).length > 1;
    return before + (isSeveral && !after ? ',' : '') + pasted + after;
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

/**
 * What a field of `tags` holds once its box reads `text`: the tags it has then, what stays in the box, and
 * whether something was turned away. A full field keeps its box empty, so no text is lost when it is sent.
 */
export function typeTags(
    tags: string[],
    text: string,
    limits: { known: KnownTag[]; max: number; longest: number },
): { tags: string[]; typed: string; refused: boolean } {
    const { tags: finished, rest } = finishedTags(text);
    const all = withTags(tags, finished, limits);
    const isFull = all.length >= limits.max;
    const cut = (tag: string) => Array.from(tag).slice(0, limits.longest).join('');
    const left = [...finished, ...(isFull ? [rest] : [])].map((tag) => cut(tag.trim()).trim());
    return { tags: all, typed: isFull ? '' : cut(rest), refused: left.some((tag) => tag && !hasTag(all, tag)) };
}

/** The tags in use that hold what is typed, those that start with it first: an arrow key leads to that one. */
export function matchingTags(known: KnownTag[], typed: string): KnownTag[] {
    const text = typed.trim().toLowerCase();
    const at = ({ tag }: KnownTag) => tag.toLowerCase().indexOf(text);

    return [...known.filter((tag) => at(tag) === 0), ...known.filter((tag) => at(tag) > 0)];
}
