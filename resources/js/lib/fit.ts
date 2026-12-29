/**
 * How many of these widths, in order, fit in `rows` lines of `room`, when a "+N" of width `more` must
 * stand after them unless all of them fit. At least one, which then gives way to the "+N" beside it.
 */
export function fitting(
    widths: number[],
    { room, rows, gap, more }: { room: number; rows: number; gap: number; more: number },
): number {
    let line = 1;
    let used = 0;
    /** The most that fit with room left for the "+N" behind them. */
    let shown = 1;

    for (const [index, width] of widths.entries()) {
        const wide = Math.min(width, room);
        if (used > 0 && used + gap + wide > room) {
            line += 1;
            used = 0;
        }
        if (line > rows) return shown;
        used += (used > 0 ? gap : 0) + wide;
        if (line < rows || used + gap + more <= room) shown = index + 1;
    }
    return widths.length;
}

/** `fitting` where the box has a height instead of a number of lines, so none of them is cut. A "+N" may be higher. */
export function fittingIn(
    widths: number[],
    {
        width,
        height,
        line,
        gap,
        rowGap,
        more,
    }: {
        width: number;
        height: number;
        line: number;
        gap: number;
        rowGap: number;
        more: { width: number; height: number };
    },
): number {
    const linesIn = (room: number) => Math.max(1, Math.floor((room + rowGap) / (line + rowGap)));
    const box = { room: width, gap, more: more.width };
    const all = fitting(widths, { ...box, rows: linesIn(height) });
    if (all === widths.length) return all;

    return fitting(widths, { ...box, rows: linesIn(height - Math.max(0, more.height - line)) });
}

/**
 * Which rows of these heights to show in `room`, when a line of height `more` must stand under them unless
 * all of them fit. Those that `matter` go first, so none of them is left out while another row is shown;
 * the caller keeps the order they stand in.
 */
export function rowsToShow(
    heights: number[],
    matters: boolean[],
    { room, more }: { room: number; more: number },
): boolean[] {
    const sum = heights.reduce((total, height) => total + height, 0);
    if (sum <= room) return heights.map(() => true);

    const shown = heights.map(() => false);
    const indexes = [...heights.keys()];
    let left = room - more;
    for (const index of [...indexes.filter((i) => matters[i]), ...indexes.filter((i) => !matters[i])]) {
        left -= heights[index];
        if (left < 0) break;
        shown[index] = true;
    }
    return shown;
}
