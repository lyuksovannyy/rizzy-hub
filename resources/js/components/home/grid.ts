// Twin of src/models/home_widget.rs: the page is COLUMNS x ROWS cells and widgets store fractions of it.
export const COLUMNS = 48;
export const ROWS = 32;

export type Cells = { x: number; y: number; w: number; h: number };
export type Fractions = Cells;

export function toCells(rect: Fractions): Cells {
    const w = clamp(Math.round(rect.w * COLUMNS), 1, COLUMNS);
    const h = clamp(Math.round(rect.h * ROWS), 1, ROWS);
    return {
        x: clamp(Math.round(rect.x * COLUMNS), 0, COLUMNS - w),
        y: clamp(Math.round(rect.y * ROWS), 0, ROWS - h),
        w,
        h,
    };
}

export function toFractions(cells: Cells): Fractions {
    return {
        x: cells.x / COLUMNS,
        y: cells.y / ROWS,
        w: cells.w / COLUMNS,
        h: cells.h / ROWS,
    };
}

/** With a gap, rects closer than that many cells count as overlapping too. */
export function overlaps(a: Cells, b: Cells, gap = 0): boolean {
    return a.x < b.x + b.w + gap && b.x < a.x + a.w + gap && a.y < b.y + b.h + gap && b.y < a.y + a.h + gap;
}

/** Moves a rect by whole cells, keeping its size and keeping it on the page. */
export function moved(start: Cells, dx: number, dy: number): Cells {
    return {
        ...start,
        x: clamp(start.x + dx, 0, COLUMNS - start.w),
        y: clamp(start.y + dy, 0, ROWS - start.h),
    };
}

export type Corner = 'nw' | 'ne' | 'sw' | 'se';

/** The smallest and largest size, in cells, a widget can be pulled to. */
export type Limits = { min: [number, number]; max: [number, number] };

const anySize: Limits = { min: [1, 1], max: [COLUMNS, ROWS] };

/** Drags one corner by whole cells; the opposite corner stays put and the size stays within its limits. */
export function resized(start: Cells, corner: Corner, dx: number, dy: number, limits: Limits = anySize): Cells {
    let left = start.x;
    let right = start.x + start.w;
    let top = start.y;
    let bottom = start.y + start.h;

    const [minW, minH] = limits.min;
    const [maxW, maxH] = limits.max;

    if (corner === 'nw' || corner === 'sw') {
        left = clamp(left + dx, Math.max(0, right - maxW), Math.max(0, right - minW));
    } else {
        right = clamp(right + dx, Math.min(COLUMNS, left + minW), Math.min(COLUMNS, left + maxW));
    }
    if (corner === 'nw' || corner === 'ne') {
        top = clamp(top + dy, Math.max(0, bottom - maxH), Math.max(0, bottom - minH));
    } else {
        bottom = clamp(bottom + dy, Math.min(ROWS, top + minH), Math.min(ROWS, top + maxH));
    }

    return { x: left, y: top, w: right - left, h: bottom - top };
}

/** A widget of this size at (x, y), pulled back onto the page. */
export function at(x: number, y: number, size: { w: number; h: number }): Cells {
    const w = clamp(size.w, 1, COLUMNS);
    const h = clamp(size.h, 1, ROWS);
    return { x: clamp(x, 0, COLUMNS - w), y: clamp(y, 0, ROWS - h), w, h };
}

/** The first free spot for a widget, trying smaller sizes when the page is full. */
export function freeSpot(taken: Cells[], sizes: { w: number; h: number }[], gap = 0): Cells | null {
    for (const size of sizes) {
        for (let y = 0; y + size.h <= ROWS; y++) {
            for (let x = 0; x + size.w <= COLUMNS; x++) {
                const spot = { x, y, ...size };
                if (!taken.some((rect) => overlaps(rect, spot, gap))) {
                    return spot;
                }
            }
        }
    }
    return null;
}

function clamp(value: number, min: number, max: number): number {
    return Math.min(Math.max(value, min), max);
}
