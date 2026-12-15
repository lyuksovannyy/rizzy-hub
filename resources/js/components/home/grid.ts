// Twin of src/models/home_widget.rs: the page is COLUMNS x ROWS cells and widgets store fractions of it.
export const COLUMNS = 24;
export const ROWS = 24;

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

export function overlaps(a: Cells, b: Cells): boolean {
    return a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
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

/** Drags one corner by whole cells; the opposite corner stays put and the widget stays at least one cell. */
export function resized(start: Cells, corner: Corner, dx: number, dy: number): Cells {
    let left = start.x;
    let right = start.x + start.w;
    let top = start.y;
    let bottom = start.y + start.h;

    if (corner === 'nw' || corner === 'sw') {
        left = clamp(left + dx, 0, right - 1);
    } else {
        right = clamp(right + dx, left + 1, COLUMNS);
    }
    if (corner === 'nw' || corner === 'ne') {
        top = clamp(top + dy, 0, bottom - 1);
    } else {
        bottom = clamp(bottom + dy, top + 1, ROWS);
    }

    return { x: left, y: top, w: right - left, h: bottom - top };
}

/** The first free spot for a widget, trying smaller sizes when the page is full. */
export function freeSpot(taken: Cells[], sizes: { w: number; h: number }[]): Cells | null {
    for (const size of sizes) {
        for (let y = 0; y + size.h <= ROWS; y++) {
            for (let x = 0; x + size.w <= COLUMNS; x++) {
                const spot = { x, y, ...size };
                if (!taken.some((rect) => overlaps(rect, spot))) {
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
