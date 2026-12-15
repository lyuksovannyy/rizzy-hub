import { router, usePage, usePoll } from '@inertiajs/react';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { KeyboardEvent as ReactKeyboardEvent, PointerEvent as ReactPointerEvent, ReactNode } from 'react';

import { COLUMNS, ROWS, at, freeSpot, moved, overlaps, resized, toCells, toFractions } from '@/components/home/grid';
import type { Cells, Corner, Limits } from '@/components/home/grid';
import WidgetMenu from '@/components/home/WidgetMenu';
import type { MenuAnchor, MenuEntry } from '@/components/home/WidgetMenu';
import {
    BookmarksWidget,
    ClockWidget,
    DeploymentsWidget,
    DeploysWidget,
    MachineWidget,
    NotesWidget,
    OverviewWidget,
    PanelsWidget,
    ProjectsWidget,
    SearchWidget,
    ServersWidget,
    ServiceCountsWidget,
    ServicesWidget,
    StatusWidget,
} from '@/components/home/widgets';
import type {
    Bookmark,
    BookmarkSource,
    HostStats,
    Overview,
    Panel,
    RecentDeployment,
    SearchScope,
    ServerRow,
} from '@/components/home/widgets';
import Button from '@/components/ui/Button';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import AppLayout from '@/layouts/AppLayout';
import { confirm } from '@/lib/confirm';
import { cn } from '@/lib/utils';
import type { Service, SharedProps } from '@/types';

type Kind =
    | 'search'
    | 'bookmarks'
    | 'projects'
    | 'service_counts'
    | 'deploys'
    | 'status'
    | 'deployments'
    | 'clock'
    | 'services'
    | 'machine'
    | 'servers'
    | 'notes'
    | 'panels'
    | 'overview';

type Style = 'card' | 'flat' | 'minimal';

// A type alias, not an interface, so Inertia accepts it as request data. x/y/w/h are fractions of the page.
type Widget = {
    id?: string | null;
    kind: Kind;
    x: number;
    y: number;
    w: number;
    h: number;
    style?: Style | null;
    lock?: boolean | null;
    scope?: SearchScope | null;
    source?: BookmarkSource | null;
};

type Placed = Cells & {
    id: string;
    kind: Kind;
    style: Style | null;
    lock: boolean;
    scope: SearchScope | null;
    source: BookmarkSource | null;
};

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

type Meta = {
    title: string;
    icon: IconName;
    /** Draws its own box (search, the bookmarks bar), so it gets no card around it. */
    bare?: boolean;
    /** Size in cells when added, then the smallest and largest it can be pulled to. */
    size: [number, number];
    limits: Limits;
    /** Kept for layouts that have it, but no longer offered. */
    retired?: boolean;
};

const catalog: Record<Kind, Meta> = {
    search: { title: 'Search', icon: 'search', bare: true, size: [16, 3], limits: { min: [6, 2], max: [24, 4] } },
    bookmarks: { title: 'Bookmarks', icon: 'bookmark', size: [16, 10], limits: { min: [6, 5], max: [24, 24] } },
    projects: { title: 'Projects', icon: 'projects', size: [6, 5], limits: { min: [4, 4], max: [12, 8] } },
    service_counts: { title: 'Services', icon: 'containers', size: [6, 5], limits: { min: [5, 4], max: [12, 8] } },
    deploys: { title: 'Deploys / 7d', icon: 'activity', size: [6, 5], limits: { min: [5, 4], max: [12, 8] } },
    status: { title: 'Status', icon: 'activity', size: [6, 6], limits: { min: [4, 5], max: [12, 8] } },
    deployments: {
        title: 'Recent deployments',
        icon: 'backups',
        size: [12, 9],
        limits: { min: [8, 5], max: [24, 24] },
    },
    clock: { title: 'Clock', icon: 'clock', size: [6, 5], limits: { min: [4, 4], max: [12, 8] } },
    services: { title: 'Service links', icon: 'link', size: [12, 8], limits: { min: [6, 4], max: [24, 24] } },
    machine: { title: 'This machine', icon: 'servers', size: [6, 7], limits: { min: [5, 6], max: [12, 10] } },
    servers: { title: 'Servers', icon: 'servers', size: [8, 8], limits: { min: [6, 4], max: [24, 24] } },
    notes: { title: 'Notes', icon: 'note', size: [8, 8], limits: { min: [4, 4], max: [24, 24] } },
    panels: { title: 'Panels', icon: 'grid', size: [16, 10], limits: { min: [6, 5], max: [24, 24] } },
    overview: {
        title: 'Overview',
        icon: 'projects',
        size: [10, 5],
        limits: { min: [8, 4], max: [24, 8] },
        retired: true,
    },
};

/** The bookmarks bar is one line high, so it has its own limits. */
const bar: Meta = { ...catalog.bookmarks, bare: true, size: [24, 2], limits: { min: [6, 2], max: [24, 3] } };

const metaOf = (widget: Placed): Meta =>
    widget.kind === 'bookmarks' && widget.style === 'minimal' ? bar : catalog[widget.kind];

// Twin of HomeWidget::defaults() in src/models/home_widget.rs.
const defaults: Placed[] = [
    { id: 'search', kind: 'search', x: 4, y: 1, w: 16, h: 3, style: null, lock: false, scope: null, source: null },
    {
        id: 'bookmarks',
        kind: 'bookmarks',
        x: 2,
        y: 5,
        w: 20,
        h: 18,
        style: null,
        lock: false,
        scope: null,
        source: null,
    },
];

const placed = (widget: Widget): Placed => ({
    id: widget.id ?? widget.kind,
    kind: widget.kind,
    style: widget.style ?? null,
    lock: widget.lock ?? false,
    scope: widget.scope ?? null,
    source: widget.source ?? null,
    ...toCells(widget),
});

const wire = ({ id, kind, style, lock, scope, source, ...cells }: Placed): Widget => ({
    id,
    kind,
    ...toFractions(cells),
    ...(style && { style }),
    ...(lock && { lock }),
    ...(scope && { scope }),
    ...(source && { source }),
});

const newId = (kind: Kind) => `${kind}-${Math.random().toString(36).slice(2, 8)}`;

const cellsOf = ({ x, y, w, h }: Cells): Cells => ({ x, y, w, h });

const corners: { corner: Corner; className: string }[] = [
    { corner: 'nw', className: '-left-1.5 -top-1.5 cursor-nwse-resize' },
    { corner: 'ne', className: '-right-1.5 -top-1.5 cursor-nesw-resize' },
    { corner: 'sw', className: '-bottom-1.5 -left-1.5 cursor-nesw-resize' },
    { corner: 'se', className: '-right-1.5 -bottom-1.5 cursor-nwse-resize' },
];

type Gesture = {
    id: string;
    mode: 'move' | Corner;
    pointerX: number;
    pointerY: number;
    start: Placed;
};

type MenuState = { anchor: MenuAnchor; target: { widget: string } | { cell: { x: number; y: number } | null } };

export default function Home(props: Props) {
    const { auth } = usePage<SharedProps>().props;
    const [customizing, setCustomizing] = useState(false);
    const [layout, setLayout] = useState<Placed[]>(() => props.widgets.map(placed));
    const [gesture, setGesture] = useState<Gesture | null>(null);
    const [draft, setDraft] = useState<Placed | null>(null);
    const [selected, setSelected] = useState<string | null>(null);
    const [menu, setMenu] = useState<MenuState | null>(null);
    const canvas = useRef<HTMLDivElement>(null);
    const addButton = useRef<HTMLButtonElement>(null);
    const grid = useGridMode();
    const height = useCanvasHeight(canvas, grid, customizing);

    // Live numbers while the page is open; paused while rearranging so nothing jumps.
    const { start, stop } = usePoll(30_000, {
        only: ['host', 'servers', 'services', 'servicesError', 'overview', 'deployments'],
    });
    useEffect(() => (customizing ? stop() : start()), [customizing, start, stop]);

    // ⌘K or Ctrl+K jumps to the first search box, as the design's hint promises.
    useEffect(() => {
        const focus = (event: KeyboardEvent) => {
            if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
                const field = document.querySelector<HTMLInputElement>('[data-home-search]:not(:disabled)');
                if (field) {
                    event.preventDefault();
                    field.focus();
                }
            }
        };
        window.addEventListener('keydown', focus);
        return () => window.removeEventListener('keydown', focus);
    }, []);

    const save = (next: Placed[]) => {
        setLayout(next);
        router.put(
            '/home/widgets',
            { widgets: next.map(wire) },
            { preserveScroll: true, preserveState: true, only: ['widgets'] },
        );
    };

    const find = (id: string) => layout.find((w) => w.id === id);
    const collides = (rect: Placed) => layout.some((other) => other.id !== rect.id && overlaps(other, rect));
    const change = (id: string, patch: Partial<Placed>) => {
        const widget = find(id);
        if (widget) {
            const next = { ...widget, ...patch };
            if (!collides(next)) {
                save(layout.map((w) => (w.id === id ? next : w)));
            }
        }
    };

    /** A style change can change the size too; the widget moves to free room if it no longer fits. */
    const reshape = (id: string, patch: Partial<Placed>) => {
        const widget = find(id);
        if (!widget) {
            return;
        }
        const next = { ...widget, ...patch };
        if (metaOf(next) !== metaOf(widget)) {
            const { size, limits } = metaOf(next);
            const fits = (w: number, h: number) => ({
                w: Math.min(Math.max(w, limits.min[0]), limits.max[0]),
                h: Math.min(Math.max(h, limits.min[1]), limits.max[1]),
            });
            const sizes = [fits(size[0], size[1]), fits(widget.w, size[1]), fits(widget.w, widget.h)];
            const others = layout.filter((o) => o.id !== id);
            const free = (rect: Cells) => !others.some((o) => overlaps(o, rect));
            const spot =
                sizes.map((s) => at(widget.x, widget.y, s)).find(free) ?? freeSpot(others, sizes) ?? cellsOf(widget);
            Object.assign(next, spot);
        }
        save(layout.map((w) => (w.id === id ? next : w)));
    };

    const remove = (id: string) => {
        if (layout.length > 1) {
            save(layout.filter((w) => w.id !== id));
            setSelected(null);
        }
    };

    const add = (kind: Kind, cell: { x: number; y: number } | null) => {
        const [w, h] = catalog[kind].size;
        const { min } = catalog[kind].limits;
        const sizes = [
            { w, h },
            { w: Math.max(min[0], Math.ceil(w / 2)), h },
            { w: Math.max(min[0], Math.ceil(w / 2)), h: Math.max(min[1], Math.ceil(h / 2)) },
            { w: min[0], h: min[1] },
        ];
        const here = cell
            ? sizes.map((size) => at(cell.x, cell.y, size)).find((rect) => !layout.some((o) => overlaps(o, rect)))
            : undefined;
        const spot = here ?? freeSpot(layout, sizes);
        if (spot) {
            const id = newId(kind);
            save([...layout, { id, kind, style: null, lock: false, scope: null, source: null, ...spot }]);
            setSelected(id);
        }
    };

    const reset = async () => {
        if (await confirm('Put the start page back to just search and bookmarks?', { action: 'Reset' })) {
            save(defaults);
            setSelected(null);
        }
    };

    const begin = (event: ReactPointerEvent, widget: Placed, mode: Gesture['mode']) => {
        if (event.button !== 0) {
            return;
        }
        event.stopPropagation();
        setSelected(widget.id);
        setMenu(null);
        if (widget.lock) {
            return;
        }
        event.preventDefault();
        (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
        setGesture({ id: widget.id, mode, pointerX: event.clientX, pointerY: event.clientY, start: widget });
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
            gesture.mode === 'move'
                ? moved(gesture.start, dx, dy)
                : resized(gesture.start, gesture.mode, dx, dy, metaOf(gesture.start).limits);
        setDraft({ ...gesture.start, ...cells });
    };

    const finish = () => {
        if (draft && gesture) {
            const start = gesture.start;
            const same = draft.x === start.x && draft.y === start.y && draft.w === start.w && draft.h === start.h;
            if (!same && !collides(draft)) {
                save(layout.map((w) => (w.id === draft.id ? draft : w)));
            }
        }
        setGesture(null);
        setDraft(null);
    };

    const cellAt = (clientX: number, clientY: number) => {
        const box = canvas.current?.getBoundingClientRect();
        if (!box) {
            return null;
        }
        return {
            x: Math.floor(((clientX - box.left) / box.width) * COLUMNS),
            y: Math.floor(((clientY - box.top) / box.height) * ROWS),
        };
    };

    // Arrow keys move the focused widget one cell, Shift with arrows resizes it, Enter opens its menu.
    const keys = (event: ReactKeyboardEvent<HTMLElement>, widget: Placed) => {
        if (event.target !== event.currentTarget) {
            return;
        }
        const steps: Record<string, [number, number]> = {
            ArrowLeft: [-1, 0],
            ArrowRight: [1, 0],
            ArrowUp: [0, -1],
            ArrowDown: [0, 1],
        };
        const step = steps[event.key];
        if (step && grid) {
            event.preventDefault();
            if (!widget.lock) {
                const cells = event.shiftKey
                    ? resized(widget, 'se', ...step, metaOf(widget).limits)
                    : moved(widget, ...step);
                change(widget.id, cells);
            }
        } else if (
            event.key === 'Enter' ||
            event.key === ' ' ||
            event.key === 'ContextMenu' ||
            (event.key === 'F10' && event.shiftKey)
        ) {
            event.preventDefault();
            setMenu({ anchor: event.currentTarget, target: { widget: widget.id } });
        } else if (event.key === 'Delete' || event.key === 'Backspace') {
            event.preventDefault();
            remove(widget.id);
        }
    };

    const widgetMenu = (widget: Placed): { title: string; entries: MenuEntry[] } => {
        const meta = metaOf(widget);
        const { min, max } = meta.limits;
        const entries: MenuEntry[] = [
            { type: 'note', label: `Size ${widget.w}×${widget.h}` },
            { type: 'note', label: `Min ${min[0]}×${min[1]} · Max ${max[0]}×${max[1]}` },
            { type: 'separator' },
        ];
        if (widget.kind === 'search') {
            entries.push({
                type: 'choice',
                label: 'Searches',
                value: widget.scope ?? 'both',
                options: [
                    { value: 'both', label: 'Panel and web', icon: 'search' },
                    { value: 'panel', label: 'Panel only', icon: 'grid' },
                    { value: 'web', label: 'Web only', icon: 'link' },
                ],
                onChange: (scope) => change(widget.id, { scope: scope === 'both' ? null : (scope as SearchScope) }),
            });
        } else if (widget.kind === 'bookmarks') {
            entries.push(
                {
                    type: 'choice',
                    label: 'Style',
                    value: widget.style === 'minimal' ? 'minimal' : 'card',
                    options: [
                        { value: 'card', label: 'Card', icon: 'grid' },
                        { value: 'minimal', label: 'Bar', icon: 'menu' },
                    ],
                    onChange: (style) => reshape(widget.id, { style: style === 'minimal' ? 'minimal' : null }),
                },
                {
                    type: 'choice',
                    label: 'Shows',
                    value: widget.source ?? 'both',
                    options: [
                        { value: 'panel', label: 'Panel pages', icon: 'home' },
                        { value: 'sites', label: 'Websites', icon: 'link' },
                        { value: 'both', label: 'Both', icon: 'bookmark' },
                    ],
                    onChange: (source) =>
                        change(widget.id, { source: source === 'both' ? null : (source as BookmarkSource) }),
                },
            );
        } else {
            entries.push({
                type: 'choice',
                label: 'Style',
                value: widget.style === 'flat' ? 'flat' : 'card',
                options: [
                    { value: 'card', label: 'Card', icon: 'grid' },
                    { value: 'flat', label: 'Flat', icon: 'menu' },
                ],
                onChange: (style) => change(widget.id, { style: style === 'flat' ? 'flat' : null }),
            });
        }
        entries.push(
            { type: 'separator' },
            {
                type: 'check',
                label: 'Lock position',
                icon: 'lock',
                checked: widget.lock,
                disabled: !grid,
                onChange: (lock) => change(widget.id, { lock }),
            },
            { type: 'separator' },
            {
                type: 'item',
                label: 'Reset',
                icon: 'sort',
                hint: 'style, settings',
                onSelect: () => reshape(widget.id, { style: null, lock: false, scope: null, source: null }),
            },
            {
                type: 'item',
                label: 'Remove',
                icon: 'delete',
                danger: true,
                disabled: layout.length <= 1,
                hint: layout.length <= 1 ? 'last one' : undefined,
                onSelect: () => remove(widget.id),
            },
        );
        return { title: meta.title, entries };
    };

    const addMenu = (cell: { x: number; y: number } | null): { title: string; entries: MenuEntry[] } => {
        const offered = (Object.keys(catalog) as Kind[]).filter((kind) => !catalog[kind].retired);
        const room = (kind: Kind) =>
            freeSpot(layout, [{ w: catalog[kind].limits.min[0], h: catalog[kind].limits.min[1] }]) !== null;
        return {
            title: 'Add widget',
            entries: [
                { type: 'note', label: 'Default size' },
                ...offered.map((kind): MenuEntry => ({
                    type: 'item',
                    label: catalog[kind].title,
                    icon: catalog[kind].icon,
                    hint: room(kind) ? `${catalog[kind].size[0]}×${catalog[kind].size[1]}` : 'no room',
                    disabled: !room(kind),
                    onSelect: () => add(kind, cell),
                })),
            ],
        };
    };

    const menuTarget = menu && 'widget' in menu.target ? find(menu.target.widget) : null;
    const openMenu = menu
        ? 'widget' in menu.target
            ? menuTarget && widgetMenu(menuTarget)
            : addMenu(menu.target.cell)
        : null;

    const body = (widget: Placed): ReactNode => {
        switch (widget.kind) {
            case 'search':
                return (
                    <SearchWidget
                        searchUrl={props.searchUrl}
                        scope={widget.scope ?? 'both'}
                        bookmarks={props.bookmarks}
                        services={props.services}
                        autoFocus={widget.id === firstSearch}
                        preview={customizing}
                    />
                );
            case 'bookmarks':
                return (
                    <BookmarksWidget
                        bookmarks={props.bookmarks}
                        source={widget.source ?? 'both'}
                        minimal={widget.style === 'minimal'}
                        onStyle={
                            customizing ? null : (minimal) => reshape(widget.id, { style: minimal ? 'minimal' : null })
                        }
                    />
                );
            case 'projects':
                return <ProjectsWidget overview={props.overview} />;
            case 'service_counts':
                return <ServiceCountsWidget overview={props.overview} />;
            case 'deploys':
                return <DeploysWidget overview={props.overview} />;
            case 'status':
                return <StatusWidget overview={props.overview} />;
            case 'deployments':
                return <DeploymentsWidget deployments={props.deployments} />;
            case 'clock':
                return <ClockWidget />;
            case 'services':
                return <ServicesWidget services={props.services} error={props.servicesError} />;
            case 'machine':
                return <MachineWidget host={props.host} />;
            case 'servers':
                return <ServersWidget servers={props.servers} />;
            case 'notes':
                return <NotesWidget note={props.note} preview={customizing} />;
            case 'panels':
                return <PanelsWidget panels={props.panels} />;
            case 'overview':
                return <OverviewWidget overview={props.overview} />;
        }
    };

    // Below the grid breakpoint the page is too narrow for fractions, so widgets stack in reading order.
    const reading = [...layout].sort((a, b) => a.y - b.y || a.x - b.x);
    const ordered = grid ? layout : reading;
    const firstSearch = reading.find((w) => w.kind === 'search')?.id;
    const running = props.services.filter((s) => s.running).length;

    return (
        <AppLayout title={customizing ? 'Customize' : 'Home'} wide>
            <div className="mx-auto flex max-w-6xl flex-col gap-4">
                <header className="flex flex-col gap-x-6 gap-y-3 md:flex-row md:items-center md:justify-between">
                    {customizing ? (
                        <div className="min-w-0 flex-1 space-y-1">
                            <h1 className="text-[28px]/tight font-semibold tracking-tight">Customize start page</h1>
                            <p className="text-fg-muted">
                                {grid
                                    ? 'Drag a widget from anywhere to move it and pull a corner to resize. Right-click a widget for its options, or an empty spot to add one.'
                                    : 'Use a widget’s menu for its options. On a wider screen you can also move and resize widgets.'}
                            </p>
                        </div>
                    ) : (
                        <div className="min-w-0 space-y-1">
                            <h1 className="text-[28px]/tight font-semibold tracking-tight">
                                Welcome back{auth ? `, ${auth.name.split(' ')[0]}` : ''}
                            </h1>
                            <p className="text-fg-muted">
                                <LocalTime />
                                {props.services.length > 0 && (
                                    <>
                                        {' · '}
                                        {running} of {props.services.length} services running
                                    </>
                                )}
                            </p>
                        </div>
                    )}
                    <div className="flex shrink-0 flex-wrap items-center gap-2">
                        {customizing ? (
                            <>
                                <Button variant="ghost" type="button" onClick={reset}>
                                    Reset
                                </Button>
                                <Button
                                    variant="ghost"
                                    type="button"
                                    icon="add"
                                    ref={addButton}
                                    aria-haspopup="menu"
                                    onClick={() =>
                                        addButton.current &&
                                        setMenu({ anchor: addButton.current, target: { cell: null } })
                                    }
                                >
                                    Add widget
                                </Button>
                                <Button
                                    type="button"
                                    onClick={() => {
                                        setCustomizing(false);
                                        setSelected(null);
                                        setMenu(null);
                                    }}
                                >
                                    Done
                                </Button>
                            </>
                        ) : (
                            <Button variant="ghost" type="button" icon="settings" onClick={() => setCustomizing(true)}>
                                Customize
                            </Button>
                        )}
                    </div>
                </header>

                <div
                    ref={canvas}
                    onPointerMove={track}
                    onPointerUp={finish}
                    onPointerCancel={finish}
                    onPointerDown={() => {
                        setSelected(null);
                        setMenu(null);
                    }}
                    onContextMenu={(event) => {
                        if (!customizing || !grid) {
                            return;
                        }
                        event.preventDefault();
                        setSelected(null);
                        setMenu({
                            anchor: { x: event.clientX, y: event.clientY },
                            target: { cell: cellAt(event.clientX, event.clientY) },
                        });
                    }}
                    className={grid ? 'relative -mx-2 touch-none' : 'flex flex-col gap-4 pb-8'}
                    style={
                        grid
                            ? {
                                  height,
                                  // A dot per cell, as on the design's customize board.
                                  backgroundImage: customizing
                                      ? 'radial-gradient(circle, var(--line-strong) 1.5px, transparent 2px)'
                                      : undefined,
                                  backgroundSize: customizing ? `${100 / COLUMNS}% ${100 / ROWS}%` : undefined,
                              }
                            : undefined
                    }
                >
                    {ordered.map((widget) => {
                        const meta = metaOf(widget);
                        const dragging = draft?.id === widget.id;
                        const shown = dragging ? draft : widget;
                        const blocked = dragging && collides(draft);
                        const flat = widget.style === 'flat';

                        return (
                            <section
                                key={widget.id}
                                aria-label={meta.title}
                                aria-roledescription={customizing ? 'movable widget' : undefined}
                                tabIndex={customizing ? 0 : undefined}
                                onPointerDown={
                                    customizing && grid ? (event) => begin(event, widget, 'move') : undefined
                                }
                                onKeyDown={customizing ? (event) => keys(event, widget) : undefined}
                                onContextMenu={
                                    customizing
                                        ? (event) => {
                                              event.preventDefault();
                                              event.stopPropagation();
                                              setSelected(widget.id);
                                              setMenu({
                                                  anchor: { x: event.clientX, y: event.clientY },
                                                  target: { widget: widget.id },
                                              });
                                          }
                                        : undefined
                                }
                                className={cn(
                                    'flex min-w-0 flex-col rounded-2xl',
                                    !meta.bare && (flat ? 'p-4' : 'card'),
                                    grid ? 'absolute' : 'relative',
                                    customizing && 'select-none focus-visible:outline-2 focus-visible:outline-fg/40',
                                    customizing &&
                                        grid &&
                                        (widget.lock ? 'cursor-default' : 'cursor-grab active:cursor-grabbing'),
                                    selected === widget.id && 'outline-2 outline-fg/25',
                                    customizing &&
                                        meta.bare &&
                                        'ring-1 ring-line-strong ring-offset-4 ring-offset-transparent',
                                    blocked && 'outline-2 outline-danger',
                                    dragging && 'z-10 shadow-lg',
                                )}
                                style={
                                    grid
                                        ? {
                                              left: `calc(${(shown.x / COLUMNS) * 100}% + 0.5rem)`,
                                              top: `calc(${(shown.y / ROWS) * 100}% + 0.5rem)`,
                                              width: `calc(${(shown.w / COLUMNS) * 100}% - 1rem)`,
                                              height: `calc(${(shown.h / ROWS) * 100}% - 1rem)`,
                                          }
                                        : meta.bare
                                          ? undefined
                                          : { maxHeight: '32rem' }
                                }
                            >
                                <div
                                    className={cn(
                                        'flex min-h-0 flex-1 flex-col',
                                        customizing && 'pointer-events-none',
                                        !grid && !meta.bare && 'overflow-y-auto',
                                    )}
                                >
                                    {body(widget)}
                                </div>
                                {customizing && widget.lock && (
                                    <span
                                        title="Locked"
                                        className="absolute -top-2.5 -right-2.5 flex size-6 items-center justify-center rounded-full border border-line-strong bg-panel text-fg-muted"
                                    >
                                        <Icon name="lock" size={12} />
                                        <span className="sr-only">Locked</span>
                                    </span>
                                )}
                                {customizing && !grid && (
                                    <button
                                        type="button"
                                        aria-label={`${meta.title} options`}
                                        aria-haspopup="menu"
                                        onClick={(event) =>
                                            setMenu({ anchor: event.currentTarget, target: { widget: widget.id } })
                                        }
                                        className="tap absolute -top-3 -right-3 size-8 justify-center rounded-full border border-line-strong bg-panel text-fg-muted shadow hover:text-fg"
                                    >
                                        <Icon name="more" size={16} />
                                    </button>
                                )}
                                {customizing &&
                                    grid &&
                                    !widget.lock &&
                                    corners.map(({ corner, className }) => (
                                        <span
                                            key={corner}
                                            aria-hidden
                                            onPointerDown={(event) => begin(event, widget, corner)}
                                            className={cn(
                                                'absolute z-20 size-3.5 rounded-[4px] bg-fg/50 hover:bg-fg/80',
                                                className,
                                            )}
                                        />
                                    ))}
                            </section>
                        );
                    })}
                </div>
            </div>

            {openMenu && menu && (
                <WidgetMenu
                    anchor={menu.anchor}
                    title={openMenu.title}
                    entries={openMenu.entries}
                    onClose={() => setMenu(null)}
                />
            )}
        </AppLayout>
    );
}

/** The time in the header, kept current to the minute. */
function LocalTime() {
    const [now, setNow] = useState(() => new Date());
    useEffect(() => {
        const timer = window.setInterval(() => setNow(new Date()), 15_000);
        return () => window.clearInterval(timer);
    }, []);

    return (
        <>
            It’s{' '}
            <time dateTime={now.toISOString()} className="font-code text-fg">
                {now.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })}
            </time>
        </>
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

/** The page fills the window below wherever the canvas starts, so y=1 is the bottom of the screen. */
function useCanvasHeight(canvas: React.RefObject<HTMLDivElement | null>, grid: boolean, customizing: boolean): number {
    const [height, setHeight] = useState(640);
    useLayoutEffect(() => {
        if (!grid) {
            return;
        }
        const measure = () => {
            const top = (canvas.current?.getBoundingClientRect().top ?? 0) + window.scrollY;
            setHeight(Math.max(480, window.innerHeight - top - 24));
        };
        measure();
        window.addEventListener('resize', measure);
        return () => window.removeEventListener('resize', measure);
    }, [canvas, grid, customizing]);
    return height;
}
