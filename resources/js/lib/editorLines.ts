/** The sizes and edits of a code field, which is always a whole number of lines tall. */

export const MIN_LINES = 4;
export const MAX_LINES = 60;

export const clampLines = (lines: number) => Math.min(MAX_LINES, Math.max(MIN_LINES, Math.round(lines)));

/** 12px on a 19px line at the usual browser font, and grown with it like every size of the panel. */
export function codeSize(rootFontSize: number) {
    return { fontSize: rootFontSize * 0.75, lineHeight: Math.round(rootFontSize * 1.1875) };
}

/** The scroll offset nearest to `top` that starts with a whole line. */
export const wholeLine = (top: number, lineHeight: number) => Math.round(top / lineHeight) * lineHeight;

/** A height read back from the browser's storage; null for anything that isn't one. */
export function readLines(stored: string | null): number | null {
    const lines = Number(stored);

    return stored && Number.isFinite(lines) ? clampLines(lines) : null;
}

/** Whether the character at `index` is the second half of a pair, or the \n of a \r\n. */
function splitsPair(text: string, index: number): boolean {
    const [before, after] = [text.charCodeAt(index - 1), text.charCodeAt(index)];

    return (before >= 0xd800 && before <= 0xdbff) || (before === 13 && after === 10);
}

/**
 * The one stretch in which two texts differ: `from` with `start` to `end` replaced by `text` is
 * `to`. An editor that only replaces that keeps its cursor and folds everywhere else.
 */
export function changedSpan(from: string, to: string): { start: number; end: number; text: string } {
    const shorter = Math.min(from.length, to.length);
    let start = 0;
    while (start < shorter && from[start] === to[start]) start++;
    if (start > 0 && (splitsPair(from, start) || splitsPair(to, start))) start--;

    let tail = 0;
    while (tail < shorter - start && from[from.length - 1 - tail] === to[to.length - 1 - tail]) tail++;
    if (tail > 0 && (splitsPair(from, from.length - tail) || splitsPair(to, to.length - tail))) tail--;

    return { start, end: from.length - tail, text: to.slice(start, to.length - tail) };
}
