import { useRef } from 'react';
import type { KeyboardEvent, PointerEvent } from 'react';

import { draggedLines, MAX_LINES, MIN_LINES, steppedLines } from '@/lib/editorLines';

/** A press that moved less is a click. */
const STILL = 3;

/**
 * The bottom edge of a code field, dragged to make the field taller or lower by whole lines. A click
 * shows the whole text, and another one goes back to the usual height, for who can't drag.
 */
export default function ResizeHandle({
    label,
    lines,
    lineHeight,
    onResize,
    onReset,
    onToggle,
}: {
    /** The name of the field it belongs to. */
    label: string;
    lines: number;
    lineHeight: number;
    onResize: (lines: number) => void;
    onReset: () => void;
    /** Between the whole text and the usual height. */
    onToggle: () => void;
}) {
    /**
     * Where the drag began, on the screen and not on the page: at the end of a page a lower field
     * makes the page scroll, and that would count as more dragging, down to the smallest height.
     */
    const grabbed = useRef<{ y: number; lines: number; moved: boolean }>(null);

    const press = (event: PointerEvent<HTMLDivElement>) => {
        if (event.button !== 0) return;
        event.currentTarget.setPointerCapture(event.pointerId);
        grabbed.current = { y: event.clientY, lines, moved: false };
    };
    const drag = (event: PointerEvent) => {
        const from = grabbed.current;
        if (!from) return;
        const moved = event.clientY - from.y;
        from.moved ||= Math.abs(moved) > STILL;
        if (from.moved) onResize(draggedLines(from.lines, moved, lineHeight));
    };
    const release = () => {
        if (grabbed.current && !grabbed.current.moved) onToggle();
        grabbed.current = null;
    };
    const letGo = () => {
        grabbed.current = null;
    };
    const step = (event: KeyboardEvent<HTMLDivElement>) => {
        const next = steppedLines(lines, event.key);
        if (next === null || event.ctrlKey || event.metaKey || event.altKey) return;
        event.preventDefault();
        onResize(next);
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
            title="Drag to change the height. Click for the whole text or the usual height."
            tabIndex={0}
            onPointerDown={press}
            onPointerMove={drag}
            onPointerUp={release}
            onLostPointerCapture={letGo}
            onDoubleClick={onReset}
            onKeyDown={step}
            className="group relative flex h-3 cursor-ns-resize touch-none items-center justify-center rounded-b-lg select-none focus-visible:-outline-offset-2 after:absolute after:inset-x-0 after:top-0 after:-bottom-3 pointer-coarse:h-5 pointer-coarse:after:-inset-y-3"
        >
            <span
                aria-hidden="true"
                className="h-1 w-10 rounded-full bg-control-edge transition-colors duration-(--motion-fast) group-hover:bg-fg-muted group-active:bg-fg"
            />
        </div>
    );
}
