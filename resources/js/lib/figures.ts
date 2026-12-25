import type { Figures } from '@/types/health';

/** From here on the hub sends an alert about a disk. */
export const DISK_FULL = 90;

/** How full something is, or null when the machine didn't say. */
export function percent(used: number | null, total: number | null): number | null {
    return used === null || !total ? null : Math.round((used / total) * 100);
}

export const memoryPercent = (figures: Figures) => percent(figures.memory_used_bytes, figures.memory_total_bytes);
export const diskPercent = (figures: Figures) => percent(figures.disk_used_bytes, figures.disk_total_bytes);

/**
 * The points of a line from 0 to 100% as SVG paths, one for each stretch without a gap. `at` is in
 * milliseconds; a stretch also ends where the hub didn't look for longer than `gap`.
 */
export function stretches(
    points: { at: number; value: number | null }[],
    [from, to]: [number, number],
    gap: number,
): string[] {
    const paths: string[] = [];
    let last: number | null = null;
    for (const { at, value } of points) {
        if (value === null) {
            last = null;
            continue;
        }
        const x = (((at - from) / (to - from)) * 100).toFixed(2);
        const place = `${x} ${(100 - Math.min(100, Math.max(0, value))).toFixed(1)}`;
        if (last === null || at - last > gap) paths.push(`M${place}`);
        // A point of its own still draws a dot, because the line's ends are round.
        paths[paths.length - 1] += `L${place}`;
        last = at;
    }
    return paths;
}
