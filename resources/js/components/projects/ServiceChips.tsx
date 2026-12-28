import { Link } from '@inertiajs/react';
import { useLayoutEffect, useRef, useState } from 'react';

import EntityIcon from '@/components/ui/EntityIcon';
import FitRow from '@/components/ui/FitRow';
import { StatusIcon, stateOf } from '@/components/ui/Status';
import { colorClass } from '@/lib/entityIcon';
import { cn } from '@/lib/utils';
import type { ProjectRow } from '@/types/inventories';

type ProjectService = ProjectRow['services'][number];

/** What a card shows of its services however low it is. */
const ROWS = 2;

/** How many lines of chips fit in `room`, all in the same unit. */
export const linesIn = (room: number, line: number, gap: number) =>
    line > 0 ? Math.max(ROWS, Math.floor((room + gap) / (line + gap))) : ROWS;

/**
 * The services of a project's card: two lines of them, and more where a neighbour makes the card higher.
 * What the card asks for stays at two lines, so the cards of a row never hold each other up.
 */
export default function ServiceChips({ services }: { services: ProjectService[] }) {
    const box = useRef<HTMLDivElement>(null);
    const [size, setSize] = useState({ rows: ROWS, least: 0 });

    useLayoutEffect(() => {
        const measure = () => {
            const list = box.current?.querySelector('ul');
            const line = list?.firstElementChild?.getBoundingClientRect().height ?? 0;
            if (!box.current || !list || line === 0) return;
            const gap = parseFloat(getComputedStyle(list).rowGap) || 0;
            const rows = linesIn(box.current.getBoundingClientRect().height, line, gap);
            const least = ROWS * line + gap;
            setSize((now) => (now.rows === rows && now.least === least ? now : { rows, least }));
        };
        measure();
        const observer = new ResizeObserver(measure);
        if (box.current) observer.observe(box.current);
        return () => observer.disconnect();
    }, []);
    const isHigher = size.rows > ROWS;

    return (
        <div
            ref={box}
            className="relative flex-1 pointer-coarse:mt-1.5"
            style={isHigher ? { minHeight: size.least } : undefined}
        >
            {/* On touch a chip's target reaches past it, so the lines stand further apart. */}
            <div className={cn('pointer-coarse:[&_ul]:gap-y-4', isHigher && 'absolute inset-x-0 top-0')}>
                <FitRow
                    items={services}
                    rows={size.rows}
                    keyOf={({ uuid }) => uuid}
                    render={(service) => <ServiceChip service={service} />}
                    label="services"
                />
            </div>
        </div>
    );
}

/** A healthy one is its icon and name; any other says how it is, in a word beside the icon. */
function ServiceChip({ service }: { service: ProjectService }) {
    const { name, icon, color, status } = service;
    const state = stateOf(status);

    return (
        <Link
            href={`/services/${service.uuid}`}
            title={name}
            // Above the card's stretched link.
            className="relative z-1 inline-flex max-w-full items-center gap-1.5 rounded-full px-2.5 py-0.5 align-top text-xs/5 ring-1 ring-line-strong ring-inset hover:bg-hover in-data-[slot=popover-content]:pointer-coarse:my-1 pointer-coarse:py-1 pointer-coarse:after:absolute pointer-coarse:after:inset-x-0 pointer-coarse:after:-inset-y-2"
        >
            <EntityIcon icon={icon} color={color} fallback="services" size={14} />
            {/* One long name must not take the row from the others; behind "+N" there is room for it. */}
            <span
                className={cn(
                    'max-w-44 min-w-0 truncate font-medium in-data-[slot=popover-content]:max-w-none',
                    color ? colorClass[color] : 'text-fg',
                )}
            >
                {name}
            </span>
            {status !== 'running' && (
                <span className="inline-flex shrink-0 items-center gap-1 text-fg-muted">
                    <StatusIcon state={state} />
                    {state.label}
                </span>
            )}
        </Link>
    );
}
