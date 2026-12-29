import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/base/popover';
import { fitting, fittingIn } from '@/lib/fit';
import { cn } from '@/lib/utils';

const line = 'flex flex-wrap items-center gap-1.5';
const moreClass = 'shrink-0 rounded-full bg-surface-2 px-2 py-0.5 text-xs/5 font-medium text-fg-muted tabular-nums';

/**
 * As many items as fit in `rows` lines, then "+N", which opens the rest on hover, focus and tap. Give
 * the items in the order they matter. With `fill`, as many lines as stand whole in the room a flex column
 * has left for them; in one as high as its content that is all of them.
 */
export default function FitRow<T>({
    items,
    rows = 1,
    keyOf,
    render,
    label,
    className,
}: {
    items: T[];
    rows?: number | 'fill';
    keyOf: (item: T) => string;
    render: (item: T) => ReactNode;
    /** What they are, in the plural: "services". */
    label: string;
    /** Other gaps between them. */
    className?: string;
}) {
    const ruler = useRef<HTMLDivElement>(null);
    const [count, setCount] = useState(items.length);

    const measure = () => {
        const element = ruler.current;
        // In a tab that is not open everything measures 0.
        if (!element || element.clientWidth === 0) return;
        const boxes = [...element.children].map((child) => child.getBoundingClientRect());
        const widths = boxes.map(({ width }) => Math.ceil(width));
        const more = widths.pop() ?? 0;
        const style = getComputedStyle(element);
        const gap = parseFloat(style.columnGap) || 0;
        // Not `clientWidth`, which rounds up: half a pixel too much room is one more line.
        const room = Math.floor(element.getBoundingClientRect().width);
        if (rows !== 'fill') {
            setCount(fitting(widths, { room, rows, gap, more }));
            return;
        }
        const heights = boxes.map(({ height }) => height);
        const pill = heights.pop() ?? 0;
        setCount(
            fittingIn(widths, {
                width: room,
                height: element.getBoundingClientRect().height,
                line: Math.max(0, ...heights),
                gap,
                rowGap: parseFloat(style.rowGap) || 0,
                more: { width: more, height: pill },
            }),
        );
    };
    const latest = useRef(measure);
    latest.current = measure;

    // After every render: an item that says something else may be wider than it was.
    useLayoutEffect(measure);
    useEffect(() => {
        const observer = new ResizeObserver(() => latest.current());
        if (ruler.current) observer.observe(ruler.current);
        void document.fonts?.ready.then(() => latest.current());
        return () => observer.disconnect();
    }, []);

    const shown = items.slice(0, count);
    const rest = items.slice(count);
    const isFilling = rows === 'fill';
    const plus = `+${rest.length}`;

    return (
        <div className={cn('relative min-w-0', isFilling && 'flex min-h-0 flex-auto flex-col overflow-hidden')}>
            {/* Every item once more, to measure: what is left out has no width to read. */}
            <div
                ref={ruler}
                aria-hidden
                inert
                className={cn(
                    line,
                    className,
                    'invisible overflow-hidden',
                    // With `fill` it also gives the box the height all of them take.
                    isFilling ? 'min-h-0 flex-auto content-start' : 'absolute inset-x-0 top-0 h-0',
                )}
            >
                {items.map((item) => (
                    <span key={keyOf(item)} className="max-w-full shrink-0">
                        {render(item)}
                    </span>
                ))}
                <span className={cn(moreClass, isFilling && 'absolute')}>+{items.length}</span>
            </div>
            <ul aria-label={label} className={cn(line, className, isFilling && 'absolute inset-x-0 top-0')}>
                {shown.map((item) => (
                    // Alone beside the "+N", a long one is cut to leave it room.
                    <li
                        key={keyOf(item)}
                        className={cn(
                            rest.length > 0 && shown.length === 1 && rows === 1 ? 'min-w-0 flex-1' : 'max-w-full',
                        )}
                    >
                        {render(item)}
                    </li>
                ))}
                {rest.length > 0 && (
                    <li className="flex">
                        <Popover>
                            <PopoverTrigger
                                openOnHover
                                delay={150}
                                closeDelay={100}
                                aria-label={`${rest.length} more ${label}`}
                                className={cn(
                                    moreClass,
                                    // Above a card's stretched link. On touch its target reaches past the pill, not the pill itself.
                                    'relative z-1 hover:text-fg aria-expanded:text-fg pointer-coarse:after:absolute pointer-coarse:after:-inset-2.5',
                                )}
                            >
                                {plus}
                            </PopoverTrigger>
                            <PopoverContent aria-label={`More ${label}`} className="w-auto max-w-80 p-3">
                                <ul className="space-y-1.5">
                                    {rest.map((item) => (
                                        <li key={keyOf(item)}>{render(item)}</li>
                                    ))}
                                </ul>
                            </PopoverContent>
                        </Popover>
                    </li>
                )}
            </ul>
        </div>
    );
}
