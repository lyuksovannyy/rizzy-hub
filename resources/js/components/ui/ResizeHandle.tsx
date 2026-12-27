import { useRef } from 'react';
import type { KeyboardEvent, PointerEvent } from 'react';

import { clampLines, MAX_LINES, MIN_LINES } from '@/lib/editorLines';

const steps: Record<string, number> = { ArrowUp: -1, ArrowDown: 1, PageUp: -5, PageDown: 5 };

/** The bottom edge of a code field, dragged to make the field taller or lower by whole lines. */
export default function ResizeHandle({
    label,
    lines,
    lineHeight,
    onResize,
    onReset,
}: {
    /** The name of the field it belongs to. */
    label: string;
    lines: number;
    lineHeight: number;
    onResize: (lines: number) => void;
    onReset: () => void;
}) {
    /**
     * Where the drag began, on the screen and not on the page: at the end of a page a lower field
     * makes the page scroll, and that would count as more dragging, down to the smallest height.
     */
    const grabbed = useRef<{ y: number; lines: number }>(null);

    const press = (event: PointerEvent<HTMLDivElement>) => {
        if (event.button !== 0) return;
        event.currentTarget.setPointerCapture(event.pointerId);
        grabbed.current = { y: event.clientY, lines };
    };
    const drag = (event: PointerEvent) => {
        if (!grabbed.current) return;
        const moved = event.clientY - grabbed.current.y;
        onResize(clampLines(grabbed.current.lines + moved / lineHeight));
    };
    const release = () => {
        grabbed.current = null;
    };
    const step = (event: KeyboardEvent<HTMLDivElement>) => {
        const by = steps[event.key];
        if (!by || event.ctrlKey || event.metaKey || event.altKey) return;
        event.preventDefault();
        onResize(clampLines(lines + by));
        // The handle moves with the edge, so it would leave the screen under the keyboard.
        const handle = event.currentTarget;
        requestAnimationFrame(() => handle.scrollIntoView({ block: 'nearest' }));
    };

    return (
        <div
            role="separator"
            aria-orientation="horizontal"
            aria-label={`Height of ${label}`}
            aria-valuenow={lines}
            aria-valuemin={MIN_LINES}
            aria-valuemax={MAX_LINES}
            aria-valuetext={`${lines} lines`}
            title="Drag to change the height, double click for the usual one"
            tabIndex={0}
            onPointerDown={press}
            onPointerMove={drag}
            onPointerUp={release}
            onLostPointerCapture={release}
            onDoubleClick={onReset}
            onKeyDown={step}
            className="group relative flex h-3 cursor-ns-resize touch-none items-center justify-center rounded-b-lg select-none focus-visible:-outline-offset-2 after:absolute after:inset-x-0 pointer-coarse:h-5 pointer-coarse:after:-inset-y-3"
        >
            <span
                aria-hidden="true"
                className="h-1 w-10 rounded-full bg-control-edge transition-colors duration-(--motion-fast) group-hover:bg-fg-muted group-active:bg-fg"
            />
        </div>
    );
}
