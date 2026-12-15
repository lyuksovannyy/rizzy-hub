import { router, usePoll } from '@inertiajs/react';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { KeyboardEvent as ReactKeyboardEvent, PointerEvent as ReactPointerEvent, ReactNode } from 'react';

import { COLUMNS, ROWS, freeSpot, moved, overlaps, resized, toCells, toFractions } from '@/components/home/grid';
import type { Cells, Corner } from '@/components/home/grid';
import {
    BookmarksWidget,
    ClockWidget,
    DeploymentsWidget,
    MachineWidget,
    OverviewWidget,
    NotesWidget,
    PanelsWidget,
    SearchWidget,
    ServersWidget,
    ServicesWidget,
} from '@/components/home/widgets';
import type { Bookmark, HostStats, Overview, Panel, RecentDeployment, ServerRow } from '@/components/home/widgets';
import Button from '@/components/ui/Button';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import AppLayout from '@/layouts/AppLayout';
import type { Service } from '@/types';

type Kind =
    | 'search'
    | 'clock'
    | 'overview'
    | 'services'
    | 'deployments'
    | 'bookmarks'
    | 'machine'
    | 'servers'
    | 'notes'
    | 'panels';

// A type alias, not an interface, so Inertia accepts it as request data. x/y/w/h are fractions of the page.
type Widget = {
    kind: Kind;
    x: number;
    y: number;
    w: number;
    h: number;
};

type Placed = { kind: Kind } & Cells;

interface Props {
    bookmarks: Bookmark[];
    panels: Panel[];
    servers: ServerRow[];
    services: Service[];
    servicesError: string | null;
    host: HostStats;
    searchUrl: string;
    widgets: Widget[];
    note: string | null;
    /** Both are null until the session is unlocked. */
    overview: Overview | null;
    deployments: RecentDeployment[] | null;
}

/** `size` is the cells a newly added widget asks for first. */
const catalog: Record<
    Kind,
    {
        title: string;
        icon: IconName;
        framed: boolean;
        size: { w: number; h: number };
    }
> = {
    search: {
        title: 'Search',
        icon: 'search',
        framed: false,
        size: { w: 16, h: 3 },
    },
    clock: { title: 'Clock', icon: 'clock', framed: true, size: { w: 6, h: 5 } },
    overview: {
        title: 'Overview',
        icon: 'projects',
        framed: true,
        size: { w: 10, h: 5 },
    },
    deployments: {
        title: 'Recent deployments',
        icon: 'activity',
        framed: true,
        size: { w: 8, h: 8 },
    },
    services: {
        title: 'Services',
        icon: 'containers',
        framed: true,
        size: { w: 12, h: 8 },
    },
    bookmarks: {
        title: 'Bookmarks',
        icon: 'bookmark',
        framed: true,
        size: { w: 16, h: 10 },
    },
    machine: {
        title: 'This machine',
        icon: 'activity',
        framed: true,
        size: { w: 6, h: 5 },
    },
    servers: {
        title: 'Servers',
        icon: 'servers',
        framed: true,
        size: { w: 8, h: 8 },
    },
    notes: { title: 'Notes', icon: 'note', framed: true, size: { w: 8, h: 8 } },
    panels: {
        title: 'Panels',
        icon: 'grid',
        framed: true,
        size: { w: 16, h: 10 },
    },
};

const corners: { corner: Corner; className: string; label: string }[] = [
    {
        corner: 'nw',
        className: '-left-1.5 -top-1.5 cursor-nwse-resize',
        label: 'top left',
    },
    {
        corner: 'ne',
        className: '-right-1.5 -top-1.5 cursor-nesw-resize',
        label: 'top right',
    },
    {
        corner: 'sw',
        className: '-bottom-1.5 -left-1.5 cursor-nesw-resize',
        label: 'bottom left',
    },
    {
        corner: 'se',
        className: '-right-1.5 -bottom-1.5 cursor-nwse-resize',
        label: 'bottom right',
    },
];

type Gesture = {
    kind: Kind;
    mode: 'move' | Corner;
    pointerX: number;
    pointerY: number;
    start: Cells;
};

export default function Home(props: Props) {
    const [customizing, setCustomizing] = useState(false);
    const [layout, setLayout] = useState<Placed[]>(() => props.widgets.map((w) => ({ kind: w.kind, ...toCells(w) })));
    const [gesture, setGesture] = useState<Gesture | null>(null);
    const [draft, setDraft] = useState<Placed | null>(null);
    const canvas = useRef<HTMLDivElement>(null);
    const grid = useGridMode();
    const height = useCanvasHeight(canvas, grid);

    // Live numbers while the page is open; paused while rearranging so nothing jumps.
    const { start, stop } = usePoll(30_000, {
        only: ['host', 'servers', 'services', 'servicesError', 'overview', 'deployments'],
    });
    useEffect(() => (customizing ? stop() : start()), [customizing, start, stop]);

    const save = (next: Placed[]) => {
        setLayout(next);
        router.put(
            '/home/widgets',
            {
                widgets: next.map(({ kind, ...cells }) => ({
                    kind,
                    ...toFractions(cells),
                })),
            },
            { preserveScroll: true, preserveState: true, only: ['widgets'] },
        );
    };

    const collides = (rect: Placed) => layout.some((other) => other.kind !== rect.kind && overlaps(other, rect));

    const place = (rect: Placed) => {
        if (!collides(rect)) {
            save(layout.map((w) => (w.kind === rect.kind ? rect : w)));
        }
    };

    const begin = (event: ReactPointerEvent, widget: Placed, mode: Gesture['mode']) => {
        if (event.button !== 0) {
            return;
        }
        event.preventDefault();
        event.stopPropagation();
        (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
        setGesture({
            kind: widget.kind,
            mode,
            pointerX: event.clientX,
            pointerY: event.clientY,
            start: widget,
        });
        setDraft(widget);
    };

    const track = (event: ReactPointerEvent) => {
        const box = canvas.current?.getBoundingClientRect();
        if (!gesture || !box) {
            return;
        }
        // The widget follows the pointer in whole cells, so it always sits on the grid.
        const dx = Math.round(((event.clientX - gesture.pointerX) / box.width) * COLUMNS);
        const dy = Math.round(((event.clientY - gesture.pointerY) / box.height) * ROWS);
        const cells =
            gesture.mode === 'move' ? moved(gesture.start, dx, dy) : resized(gesture.start, gesture.mode, dx, dy);
        setDraft({ kind: gesture.kind, ...cells });
    };

    const finish = () => {
        if (draft) {
            place(draft);
        }
        setGesture(null);
        setDraft(null);
    };

    // Arrow keys move the focused widget one cell; with Shift they grow or shrink it from the bottom right.
    const nudge = (event: ReactKeyboardEvent, widget: Placed) => {
        const steps: Record<string, [number, number]> = {
            ArrowLeft: [-1, 0],
            ArrowRight: [1, 0],
            ArrowUp: [0, -1],
            ArrowDown: [0, 1],
        };
        const step = steps[event.key];
        if (!step) {
            return;
        }
        event.preventDefault();
        const cells = event.shiftKey ? resized(widget, 'se', ...step) : moved(widget, ...step);
        place({ kind: widget.kind, ...cells });
    };

    const hidden = (Object.keys(catalog) as Kind[]).filter((kind) => !layout.some((w) => w.kind === kind));
    const add = (kind: Kind) => {
        const { w, h } = catalog[kind].size;
        const spot = freeSpot(layout, [
            { w, h },
            { w: Math.ceil(w / 2), h },
            { w: Math.ceil(w / 2), h: Math.ceil(h / 2) },
            { w: 4, h: 3 },
        ]);
        if (spot) {
            save([...layout, { kind, ...spot }]);
        }
    };
    const roomLeft = freeSpot(layout, [{ w: 4, h: 3 }]) !== null;

    const body = (kind: Kind): ReactNode => {
        switch (kind) {
            case 'search':
                return <SearchWidget searchUrl={props.searchUrl} />;
            case 'clock':
                return <ClockWidget />;
            case 'overview':
                return <OverviewWidget overview={props.overview} />;
            case 'deployments':
                return <DeploymentsWidget deployments={props.deployments} />;
            case 'services':
                return <ServicesWidget services={props.services} error={props.servicesError} />;
            case 'bookmarks':
                return <BookmarksWidget bookmarks={props.bookmarks} editing={customizing} />;
            case 'machine':
                return <MachineWidget host={props.host} />;
            case 'servers':
                return <ServersWidget servers={props.servers} />;
            case 'notes':
                return <NotesWidget note={props.note} />;
            case 'panels':
                return <PanelsWidget panels={props.panels} editing={customizing} />;
        }
    };

    // Below the grid breakpoint the page is too narrow for fractions, so widgets stack in reading order.
    const ordered = grid ? layout : [...layout].sort((a, b) => a.y - b.y || a.x - b.x);

    return (
        <AppLayout title="Home" wide>
            {/* The start page is only widgets; the heading is for screen readers. */}
            <h1 className="sr-only">Home</h1>

            <div
                ref={canvas}
                onPointerMove={track}
                onPointerUp={finish}
                onPointerCancel={finish}
                className={grid ? 'relative touch-none' : 'flex flex-col gap-4 pb-16'}
                style={
                    grid
                        ? {
                              height,
                              backgroundImage: customizing
                                  ? `linear-gradient(to right, var(--line) 1px, transparent 1px), linear-gradient(to bottom, var(--line) 1px, transparent 1px)`
                                  : undefined,
                              backgroundSize: customizing ? `${100 / COLUMNS}% ${100 / ROWS}%` : undefined,
                          }
                        : undefined
                }
            >
                {ordered.map((widget, index) => {
                    const meta = catalog[widget.kind];
                    const framed = meta.framed;
                    const shown = draft?.kind === widget.kind ? draft : widget;
                    const blocked = draft?.kind === widget.kind && collides(draft);

                    return (
                        <section
                            key={widget.kind}
                            aria-label={meta.title}
                            className={`flex min-w-0 animate-enter flex-col ${framed ? 'card gap-3' : 'justify-center rounded-xl'} ${
                                grid ? 'absolute' : ''
                            } ${blocked ? 'ring-2 ring-danger' : customizing ? 'ring-1 ring-line-strong' : ''} ${
                                draft?.kind === widget.kind ? 'z-10 shadow-lg' : ''
                            }`}
                            style={{
                                animationDelay: `${Math.min(index, 8) * 30}ms`,
                                ...(grid
                                    ? {
                                          left: `calc(${(shown.x / COLUMNS) * 100}% + 0.5rem)`,
                                          top: `calc(${(shown.y / ROWS) * 100}% + 0.5rem)`,
                                          width: `calc(${(shown.w / COLUMNS) * 100}% - 1rem)`,
                                          height: `calc(${(shown.h / ROWS) * 100}% - 1rem)`,
                                      }
                                    : {}),
                            }}
                        >
                            {(framed || customizing) && (
                                // Unframed widgets (search) keep their look while editing; their controls float above them.
                                <header
                                    className={`flex min-w-0 shrink-0 items-center gap-2 ${
                                        framed
                                            ? ''
                                            : 'absolute -top-4 left-3 z-20 rounded-full border border-line-strong bg-surface px-2 py-0.5 shadow'
                                    }`}
                                >
                                    {customizing && grid && (
                                        <button
                                            type="button"
                                            aria-label={`Move ${meta.title}. Arrow keys move it, Shift with arrows resizes it.`}
                                            title="Drag to move"
                                            onPointerDown={(event) => begin(event, widget, 'move')}
                                            onKeyDown={(event) => nudge(event, widget)}
                                            className="tap cursor-grab justify-center rounded p-1 text-fg-subtle hover:bg-surface-2 hover:text-fg active:cursor-grabbing"
                                        >
                                            <Icon name="grip" size={14} />
                                        </button>
                                    )}
                                    <h2 className="label mb-0 flex min-w-0 items-center gap-1.5 truncate">
                                        <Icon name={meta.icon} size={14} />
                                        {meta.title}
                                    </h2>
                                    {customizing && layout.length > 1 && (
                                        <button
                                            type="button"
                                            title={`Remove ${meta.title}`}
                                            aria-label={`Remove ${meta.title}`}
                                            onClick={() => save(layout.filter((w) => w.kind !== widget.kind))}
                                            className="tap ml-auto justify-center p-1.5 text-fg-muted hover:bg-surface-2 hover:text-fg"
                                        >
                                            <Icon name="close" size={14} />
                                        </button>
                                    )}
                                </header>
                            )}
                            <div
                                className={`min-h-0 ${grid ? 'flex-1 overflow-auto' : ''} ${customizing ? 'pointer-events-none select-none' : ''}`}
                            >
                                {body(widget.kind)}
                            </div>
                            {customizing &&
                                grid &&
                                corners.map(({ corner, className, label }) => (
                                    <span
                                        key={corner}
                                        aria-hidden
                                        title={`Drag the ${label} corner to resize`}
                                        onPointerDown={(event) => begin(event, widget, corner)}
                                        className={`absolute z-20 h-3 w-3 rounded-sm border border-accent-ink bg-surface ${className}`}
                                    />
                                ))}
                        </section>
                    );
                })}
            </div>

            <div className="fixed right-4 bottom-4 z-20 flex max-w-[calc(100vw-2rem)] flex-col items-end gap-2">
                {customizing && (
                    <div className="card flex animate-enter flex-wrap items-center justify-end gap-2 p-3 shadow-lg">
                        {hidden.length === 0 ? (
                            <span className="text-sm text-fg-muted">Every widget is on the page.</span>
                        ) : !roomLeft ? (
                            <span className="text-sm text-fg-muted">
                                The page is full. Shrink or remove a widget to add another.
                            </span>
                        ) : (
                            <>
                                <span className="text-sm text-fg-muted">Add:</span>
                                {hidden.map((kind) => (
                                    <button
                                        key={kind}
                                        type="button"
                                        onClick={() => add(kind)}
                                        className="inline-flex items-center gap-1.5 rounded-full border border-line-strong px-3 py-1 text-sm hover:border-accent-ink hover:text-accent-ink"
                                    >
                                        <Icon name="add" size={14} />
                                        {catalog[kind].title}
                                    </button>
                                ))}
                            </>
                        )}
                    </div>
                )}
                <Button
                    variant={customizing ? 'primary' : 'ghost'}
                    icon={customizing ? 'check' : 'settings'}
                    onClick={() => setCustomizing(!customizing)}
                    className="shadow-lg"
                >
                    {customizing ? 'Done' : 'Customize'}
                </Button>
            </div>
        </AppLayout>
    );
}

/** The grid needs room; phones get a stacked list instead. */
function useGridMode(): boolean {
    const query = '(min-width: 768px)';
    const [matches, setMatches] = useState(() => typeof window !== 'undefined' && matchMedia(query).matches);
    useEffect(() => {
        const list = matchMedia(query);
        const change = () => setMatches(list.matches);
        change();
        list.addEventListener('change', change);
        return () => list.removeEventListener('change', change);
    }, []);
    return matches;
}

/** The page fills the window below wherever the canvas starts, so y=1 is the bottom of the screen, above the Customize button. */
function useCanvasHeight(canvas: React.RefObject<HTMLDivElement | null>, grid: boolean): number {
    const [height, setHeight] = useState(640);
    useLayoutEffect(() => {
        if (!grid) {
            return;
        }
        const measure = () => {
            const top = (canvas.current?.getBoundingClientRect().top ?? 0) + window.scrollY;
            setHeight(Math.max(480, window.innerHeight - top - 64));
        };
        measure();
        window.addEventListener('resize', measure);
        return () => window.removeEventListener('resize', measure);
    }, [canvas, grid]);
    return height;
}
