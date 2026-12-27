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
