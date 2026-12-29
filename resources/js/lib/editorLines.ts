/** The sizes and edits of a code field, which is always a whole number of lines tall. */

export const MIN_LINES = 4;
export const MAX_LINES = 60;

export const clampLines = (lines: number) => Math.min(MAX_LINES, Math.max(MIN_LINES, Math.round(lines)));

/** The height after the edge of a field `lines` tall was dragged by `moved` pixels. */
export const draggedLines = (lines: number, moved: number, lineHeight: number) =>
    clampLines(lines + moved / lineHeight);

const steps: Record<string, number> = { ArrowUp: -1, ArrowDown: 1, PageUp: -5, PageDown: 5 };

/** The height after a key on the edge; null for a key that doesn't change it. */
export const steppedLines = (lines: number, key: string): number | null =>
    key in steps ? clampLines(lines + steps[key]) : null;

/** 12px on a 19px line at the usual browser font, and grown with it like every size of the panel. */
export function codeSize(rootFontSize: number) {
    return { fontSize: rootFontSize * 0.75, lineHeight: Math.round(rootFontSize * 1.1875) };
}

/** The scroll offset nearest to `top` that starts with a whole line. */
export const wholeLine = (top: number, lineHeight: number) => Math.round(top / lineHeight) * lineHeight;

/**
 * Brings a line of a code field into view on the page, `top` pixels below the top of `field`, clear of
 * what sticks to the page's edges. The field itself can be taller than the window.
 */
export function showOnPage(field: HTMLElement, top: number, lineHeight: number) {
    const mark = document.createElement('div');
    mark.style.cssText = `position: absolute; left: 0; width: 1px; top: ${field.offsetTop + top}px; height: ${lineHeight}px; scroll-margin-block: ${2 * lineHeight}px`;
    field.offsetParent?.append(mark);
    mark.scrollIntoView({ block: 'nearest', behavior: 'instant' });
    mark.remove();
}

/** A height read back from the browser's storage; null for anything that isn't one. */
export function readLines(stored: string | null): number | null {
    const lines = Number(stored);

    return stored && Number.isFinite(lines) ? clampLines(lines) : null;
}

/** The text with every line ending as a plain field gives it back: `\n`, whatever was put in. */
export const plainBreaks = (text: string) => text.replace(/\r\n?/g, '\n');

/** Whether most lines end the Windows way, which is how Monaco then ends all of them. */
function endsLinesWithCrlf(text: string): boolean {
    const returns = text.split('\r').length - 1;

    return returns > (plainBreaks(text).split('\n').length - 1) / 2;
}

/**
 * What a plain field opened with `opened` really holds when it says `shown`. The field loses the
 * line endings, so an untouched text is `opened` itself and an edited one gets its endings back.
 */
export function textInField(opened: string, shown: string): string {
    if (shown === plainBreaks(opened)) return opened;

    return endsLinesWithCrlf(opened) ? shown.replace(/\n/g, '\r\n') : shown;
}

/** Line and column, both from 1, of the character at `offset` in a plain field's text. */
export function placeAt(shown: string, offset: number): { lineNumber: number; column: number } {
    const lines = shown.slice(0, offset).split('\n');

    return { lineNumber: lines.length, column: lines[lines.length - 1].length + 1 };
}

/** Where line `line`, from 1, of a plain field's text begins. A line past the end means the last one. */
export function startOfLine(shown: string, line: number): { offset: number; lineNumber: number } {
    const lines = shown.split('\n');
    const lineNumber = Math.min(Math.max(line, 1), lines.length);

    return { offset: lines.slice(0, lineNumber - 1).reduce((sum, { length }) => sum + length + 1, 0), lineNumber };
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
