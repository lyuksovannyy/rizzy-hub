import { router, usePage, usePoll } from '@inertiajs/react';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { KeyboardEvent as ReactKeyboardEvent, PointerEvent as ReactPointerEvent, ReactNode } from 'react';

import { COLUMNS, ROWS, at, freeSpot, moved, overlaps, resized, toCells, toFractions } from '@/components/home/grid';
import type { Cells, Corner, Limits } from '@/components/home/grid';
import WidgetMenu from '@/components/home/WidgetMenu';
import type { MenuAnchor, MenuEntry, MenuIcon } from '@/components/home/WidgetMenu';
import {
    BookmarksWidget,
    ClockWidget,
    DeploymentsWidget,
    HiddenWidget,
    DeploysWidget,
    MachineWidget,
    NotesWidget,
    OverviewWidget,
    PanelsWidget,
    ProjectsWidget,
    SearchWidget,
    ServersWidget,
    TitleShown,
    engines,
    fillGreeting,
    greetingFields,
    sortServers,
    ServiceCountsWidget,
    ServicesWidget,
    StatusWidget,
} from '@/components/home/widgets';
import type {
    Bookmark,
    BookmarkSource,
    ClockHours,
    Engine,
    GreetingMode,
    HostStats,
    Overview,
    Panel,
    Privacy,
    RecentDeployment,
    SearchScope,
    ServerRow,
    ServerSort,
} from '@/components/home/widgets';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import Time from '@/components/ui/Time';
import AppLayout from '@/layouts/AppLayout';
import { isSearchKey } from '@/lib/searchKey';
import { requestUnlock, useUnlocked } from '@/lib/unlock';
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
    engine?: Engine | null;
    source?: BookmarkSource | null;
    groups?: 'titles' | 'separators' | null;
    background?: boolean | null;
    title?: boolean | null;
    greeting?: GreetingMode | null;
    greetings?: string | null;
    clock?: ClockHours | null;
    seconds?: boolean | null;
    date?: boolean | null;
    sort?: ServerSort | null;
    order?: string[] | null;
    privacy?: Privacy | null;
    /** Before `privacy`: false hid a servers widget's addresses always. */
    addresses?: boolean | null;
};

type Placed = Cells & {
    id: string;
    kind: Kind;
    style: Style | null;
    lock: boolean;
    scope: SearchScope | null;
    engine: Engine | null;
    source: BookmarkSource | null;
    /** Bookmarks: name each group, or only separate them. */
    separators: boolean;
    /** False hides the card; legacy 'flat' widgets read as off too. */
    background: boolean;
    /** False hides the widget's own title. */
    title: boolean;
    /** Clock: what it says under the date, and the person's own lines for 'custom'. */
    greeting: GreetingMode;
    greetings: string;
    hours: ClockHours;
    seconds: boolean;
    date: boolean;
    /** Servers: the order of the rows and the person's own order for 'custom'. */
    sort: ServerSort;
    order: string[];
    /** What it keeps back: all of it while locked, or a servers widget's addresses. */
    privacy: Privacy | null;
};

/**
 * While locked, what only hidden widgets would show is left out: null lists, missing numbers.
 * One visible widget of a kind still gets its data.
 */
interface Props {
    bookmarks: Bookmark[] | null;
    panels: Panel[] | null;
    servers: ServerRow[] | null;
    services: Service[] | null;
    servicesError: string | null;
    host: HostStats | null;
    searchUrl: string;
    widgets: Widget[];
    note: string | null;
    noteHidden: boolean;
    overview: Overview;
    deployments: RecentDeployment[] | null;
    /** The hub's clock when the page was made: an instant, its zone and that zone's offset and name. */
    serverTime: { at: number; zone: string | null; offset: number; label: string };
}

type Meta = {
    title: string;
    icon: IconName;
    /** One line on what the widget is for, shown in its menu. */
    about: string;
    /** Has no title of its own to show or hide. */
    untitled?: boolean;
    /** Draws its own box (search, the bookmarks bar), so it gets no card around it. */
    bare?: boolean;
    /** Size in cells when added, then the smallest and largest it can be pulled to. */
    size: [number, number];
    limits: Limits;
    /** Kept for layouts that have it, but no longer offered. */
    retired?: boolean;
};

// Sizes in cells of the 48 x 32 grid, after the design's customize board.
const catalog: Record<Kind, Meta> = {
    search: {
        title: 'Search',
        icon: 'search',
        about: 'Searches this panel, your bookmarks and the web.',
        untitled: true,
        bare: true,
        size: [24, 2],
        limits: { min: [14, 2], max: [48, 3] },
    },
    bookmarks: {
        title: 'Bookmarks',
        icon: 'bookmark',
        about: 'Your links to panel pages and websites, in groups.',
        size: [24, 18],
        limits: { min: [14, 10], max: [48, 24] },
    },
    projects: {
        title: 'Projects',
        icon: 'projects',
        about: 'How many projects and services you have.',
        size: [11, 8],
        limits: { min: [9, 7], max: [20, 10] },
    },
    service_counts: {
        title: 'Services',
        icon: 'containers',
        about: 'Your services, split by where they come from.',
        size: [11, 8],
        limits: { min: [10, 7], max: [20, 10] },
    },
    deploys: {
        title: 'Deploys / 7d',
        icon: 'deploy',
        about: 'Deploys over the last seven days.',
        size: [11, 8],
        limits: { min: [10, 7], max: [20, 10] },
    },
    status: {
        title: 'Status',
        icon: 'activity',
        about: 'How many services are healthy, need attention or don’t run.',
        size: [11, 8],
        limits: { min: [9, 8], max: [20, 10] },
    },
    deployments: {
        title: 'Recent deployments',
        icon: 'backups',
        about: 'The latest deploys and how they went.',
        size: [24, 14],
        limits: { min: [18, 9], max: [48, 18] },
    },
    clock: {
        title: 'Clock',
        icon: 'clock',
        about: 'The time, the date and a greeting.',
        size: [11, 8],
        limits: { min: [9, 7], max: [20, 10] },
    },
    services: {
        title: 'Service links',
        icon: 'link',
        about: 'Opens the services on this machine that have a web address.',
        size: [24, 12],
        limits: { min: [12, 6], max: [48, 24] },
    },
    machine: {
        title: 'This machine',
        icon: 'servers',
        about: 'Load, memory and disk of the machine the hub runs on.',
        size: [12, 11],
        limits: { min: [10, 10], max: [20, 14] },
    },
    servers: {
        title: 'Servers',
        icon: 'servers',
        about: 'Your servers and whether the hub can reach them.',
        size: [16, 12],
        limits: { min: [12, 7], max: [48, 24] },
    },
    notes: {
        title: 'Notes',
        icon: 'note',
        about: 'A private note that saves as you type.',
        size: [16, 12],
        limits: { min: [8, 6], max: [48, 24] },
    },
    panels: {
        title: 'Panels',
        icon: 'grid',
        about: 'Other web pages, such as Grafana charts, shown here.',
        size: [24, 16],
        limits: { min: [12, 8], max: [48, 32] },
    },
    overview: {
        title: 'Overview',
        icon: 'projects',
        about: 'Projects, services and their health in one card.',
        untitled: true,
        size: [20, 8],
        limits: { min: [16, 6], max: [48, 10] },
        retired: true,
    },
};

/** The bookmarks bar is one line high, so it has its own limits. */
const bar: Meta = {
    ...catalog.bookmarks,
    untitled: true,
    bare: true,
    size: [48, 2],
    limits: { min: [12, 2], max: [48, 3] },
};

const metaOf = (widget: Placed): Meta =>
    widget.kind === 'bookmarks' && widget.style === 'minimal' ? bar : catalog[widget.kind];

const make = (kind: Kind, x: number, y: number, w: number, h: number): Placed => ({
    id: kind,
    kind,
    x,
    y,
    w,
    h,
    style: null,
    lock: false,
    scope: null,
    engine: null,
    source: null,
    separators: false,
    background: true,
    title: true,
    greeting: 'time',
    greetings: '',
    hours: 'auto',
    seconds: false,
    date: true,
    sort: 'name',
    order: [],
    privacy: null,
});

// Twin of HomeWidget::defaults() in src/models/home_widget.rs.
const defaults: Placed[] = [
    make('search', 12, 1, 24, 2),
    make('projects', 0, 4, 11, 8),
    make('service_counts', 12, 4, 11, 8),
    make('deploys', 24, 4, 11, 8),
    make('status', 36, 4, 11, 8),
    make('deployments', 0, 13, 28, 14),
    make('bookmarks', 29, 13, 18, 14),
];

const placed = (widget: Widget): Placed => ({
    id: widget.id ?? widget.kind,
    kind: widget.kind,
    style: widget.style ?? null,
    lock: widget.lock ?? false,
    scope: widget.scope ?? null,
    engine: widget.engine ?? null,
    source: widget.source ?? null,
    separators: widget.groups === 'separators',
    background: widget.background !== false && widget.style !== 'flat',
    title: widget.title !== false,
    greeting: widget.greeting ?? 'time',
    greetings: widget.greetings ?? '',
    hours: widget.clock ?? 'auto',
    seconds: widget.seconds === true,
    date: widget.date !== false,
    sort: widget.sort ?? 'name',
    order: widget.order ?? [],
    privacy: widget.privacy ?? (widget.addresses === false && widget.kind === 'servers' ? 'addresses_always' : null),
    ...toCells(widget),
});

const wire = ({
    id,
    kind,
    style,
    lock,
    scope,
    engine,
    source,
    separators,
    background,
    title,
    greeting,
    greetings,
    hours,
    seconds,
    date,
    sort,
    order,
    privacy,
    ...cells
}: Placed): Widget => ({
    id,
    kind,
    ...toFractions(cells),
    ...(style && { style }),
    ...(lock && { lock }),
    ...(scope && { scope }),
    ...(engine && { engine }),
    ...(source && { source }),
    ...(separators && { groups: 'separators' as const }),
    ...(!background && { background: false }),
    ...(!title && { title: false }),
    ...(greeting !== 'time' && { greeting }),
    ...(greetings && { greetings }),
    ...(hours !== 'auto' && { clock: hours }),
    ...(seconds && { seconds }),
    ...(!date && { date: false }),
    ...(sort !== 'name' && { sort }),
    ...(order.length > 0 && { order }),
    ...(privacy && { privacy }),
});

/** Widgets that show nothing of the hub or the person; the rest can hide while locked. Twin of NOTHING_TO_HIDE. */
const nothingToHide: Kind[] = ['search', 'clock'];
/** The stat cards, whose title is a small caption. */
const statKinds: Kind[] = ['projects', 'service_counts', 'deploys', 'status'];

const privacyLabels: Record<Privacy, string> = {
    hidden: 'Hidden while locked',
    addresses: 'Addresses hidden while locked',
    addresses_always: 'Addresses hidden',
};

const newId = (kind: Kind) => `${kind}-${Math.random().toString(36).slice(2, 8)}`;

const GAP = 1;
const opaque = 'linear-gradient(var(--surface), var(--surface)), var(--panel)';
/** Padding around the grid, and how far a widget reaches past its cells, in pixels (the design's 12 and 3). */
const PAD = 12;
const BLEED = 3;

/**
 * The least height of a cell, in rem like the text in it: a list at its smallest size still shows a row and
 * what is left out. A window too low for the whole board scrolls.
 */
const LEAST = 1.25;

const cellsOf = ({ x, y, w, h }: Cells): Cells => ({ x, y, w, h });

// Squares tucked behind the card's rounded corners, as in the design: only the corner shows.
const corners: { corner: Corner; className: string }[] = [
    { corner: 'nw', className: '-left-0.5 -top-0.5 cursor-nwse-resize' },
    { corner: 'ne', className: '-right-0.5 -top-0.5 cursor-nesw-resize' },
    { corner: 'sw', className: '-bottom-0.5 -left-0.5 cursor-nesw-resize' },
    { corner: 'se', className: '-right-0.5 -bottom-0.5 cursor-nwse-resize' },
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
    const unlocked = useUnlocked();
    const draftKey = `${DRAFT}:${auth?.id ?? 'guest'}`;
    // Customizing needs full access. An unsaved draft survives a reload and reopens, once unlocked.
    const [customizing, setCustomizing] = useState(() => unlocked && readDraft(draftKey) !== null);
    const [layout, setLayout] = useState<Placed[]>(() =>
        ((unlocked && readDraft(draftKey)) || props.widgets).map(placed),
    );
    const saved = props.widgets.map(placed);
    const changed = JSON.stringify(layout.map(wire)) !== JSON.stringify(saved.map(wire));
    const [saving, setSaving] = useState(false);
    const [gesture, setGesture] = useState<Gesture | null>(null);
    const [draft, setDraft] = useState<Placed | null>(null);
    const [selected, setSelected] = useState<string | null>(null);
    const [menu, setMenu] = useState<MenuState | null>(null);
    const [editing, setEditing] = useState<{ widget: string; what: 'greetings' | 'order' } | null>(null);
    const canvas = useRef<HTMLDivElement>(null);
    const grid = useGridMode();
    const frame = useRef<HTMLDivElement>(null);
    const cell = useCellSize(frame, grid, customizing);

    // Live numbers while the page is open; paused while rearranging so nothing jumps.
    const { start, stop } = usePoll(30_000, {
        only: ['host', 'servers', 'services', 'servicesError', 'overview', 'deployments'],
    });
    useEffect(() => (customizing ? stop() : start()), [customizing, start, stop]);

    // ⌘K or Ctrl+K jumps to the first search box, as the design's hint promises.
    useEffect(() => {
        const focus = (event: KeyboardEvent) => {
            if (!isSearchKey(event)) return;
            const field = document.querySelector<HTMLInputElement>('[data-home-search]:not(:disabled)');
            if (!field) return;
            event.preventDefault();
            field.focus();
        };
        window.addEventListener('keydown', focus);
        return () => window.removeEventListener('keydown', focus);
    }, []);

    // Typing anywhere on the page starts a search, unless the key is a shortcut or something else takes typing.
    useEffect(() => {
        if (customizing) {
            return;
        }
        const typeToSearch = (event: KeyboardEvent) => {
            if (
                event.defaultPrevented ||
                event.ctrlKey ||
                event.metaKey ||
                event.altKey ||
                event.isComposing ||
                event.key.length !== 1 ||
                event.key === ' '
            ) {
                return;
            }
            const target = event.target as HTMLElement | null;
            const typing = target?.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"]');
            const overlay = document.querySelector('[role="dialog"], [role="alertdialog"], [role="menu"]');
            const field = document.querySelector<HTMLInputElement>('[data-home-search]:not(:disabled)');
            if (!typing && !overlay && field) {
                // Focused during keydown, so the key's character lands in the field.
                field.focus();
            }
        };
        window.addEventListener('keydown', typeToSearch);
        return () => window.removeEventListener('keydown', typeToSearch);
    }, [customizing]);

    // Every change while customizing lands in the draft; only Save sends it to the server.
    const save = (next: Placed[]) => {
        setLayout(next);
        writeDraft(draftKey, next.map(wire));
    };

    const leave = () => {
        setCustomizing(false);
        setSelected(null);
        setMenu(null);
    };

    const commit = () => {
        router.put(
            '/home/widgets',
            { widgets: layout.map(wire) },
            {
                preserveScroll: true,
                preserveState: true,
                onStart: () => setSaving(true),
                onFinish: () => setSaving(false),
                // A save refused while locked comes back too, without the flash: the draft stays,
                // and losing full access closes customize mode and asks to unlock.
                onSuccess: (page) => {
                    if (page.flash.saved === 'layout') {
                        writeDraft(draftKey, null);
                        leave();
                    }
                },
            },
        );
    };

    const cancel = () => {
        writeDraft(draftKey, null);
        setLayout(saved);
        leave();
    };

    const customize = () => {
        setLayout((readDraft(draftKey) ?? props.widgets).map(placed));
        setCustomizing(true);
    };

    // Locked, the button asks to unlock first and opens customize mode after.
    const askToCustomize = (trigger: HTMLElement) =>
        unlocked ? customize() : requestUnlock(undefined, trigger, customize);

    // Drafts used to be kept under one key for every account on the browser.
    useEffect(() => writeDraft(DRAFT, null), []);

    // Full access ran out mid-customize: the draft stays for later, the page shows what is saved.
    useEffect(() => {
        if (customizing && !unlocked) {
            setCustomizing(false);
            setSelected(null);
            setMenu(null);
            requestUnlock(undefined, null, customize);
        }
    }, [customizing, unlocked]);

    const find = (id: string) => layout.find((w) => w.id === id);
    // Widgets keep at least one empty cell between them, as on the design's board.
    const collides = (rect: Placed) => layout.some((other) => other.id !== rect.id && overlaps(other, rect, GAP));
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
            const free = (rect: Cells) => !others.some((o) => overlaps(o, rect, GAP));
            const spot =
                sizes.map((s) => at(widget.x, widget.y, s)).find(free) ??
                freeSpot(others, sizes, GAP) ??
                cellsOf(widget);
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

    // Delete removes the selected widget, wherever focus is, unless a field or a menu has the key.
    useEffect(() => {
        if (!customizing || !selected) {
            return;
        }
        const press = (event: KeyboardEvent) => {
            const target = event.target as HTMLElement | null;
            if (
                event.defaultPrevented ||
                (event.key !== 'Delete' && event.key !== 'Backspace') ||
                target?.closest('input, textarea, select, [contenteditable], [role="menu"], [role="dialog"]')
            ) {
                return;
            }
            event.preventDefault();
            remove(selected);
        };
        window.addEventListener('keydown', press);
        return () => window.removeEventListener('keydown', press);
    });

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
            ? sizes.map((size) => at(cell.x, cell.y, size)).find((rect) => !layout.some((o) => overlaps(o, rect, GAP)))
            : undefined;
        const spot = here ?? freeSpot(layout, sizes, GAP);
        if (spot) {
            const id = newId(kind);
            save([...layout, { ...make(kind, 0, 0, 0, 0), id, ...spot }]);
            setSelected(id);
        }
    };

    // Only the draft changes, so Cancel still undoes it.
    const reset = () => {
        save(defaults);
        setSelected(null);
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
        if (!gesture) {
            return;
        }
        // The widget follows the pointer in whole cells, so it always sits on the grid.
        const dx = Math.round((event.clientX - gesture.pointerX) / cell.w);
        const dy = Math.round((event.clientY - gesture.pointerY) / cell.h);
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
            x: Math.floor((clientX - box.left - PAD) / cell.w),
            y: Math.floor((clientY - box.top - PAD) / cell.h),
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

    const edit = (widget: string, what: 'greetings' | 'order') => {
        setMenu(null);
        setEditing({ widget, what });
    };

    const widgetMenu = (widget: Placed): { title: string; about: string; entries: MenuEntry[] } => {
        const meta = metaOf(widget);
        const entries: MenuEntry[] = [
            {
                type: 'check',
                label: 'Background',
                icon: 'eye',
                checked: widget.background,
                onChange: (background) =>
                    change(widget.id, { background, style: widget.style === 'flat' ? null : widget.style }),
            },
            {
                type: 'check',
                label: 'Lock position',
                icon: 'lock',
                checked: widget.lock,
                disabled: !grid,
                onChange: (lock) => change(widget.id, { lock }),
            },
            {
                type: 'item',
                label: 'Reset',
                icon: 'sort',
                hint: 'options',
                // Everything but where it sits and how big it is; a bookmarks bar becomes a card again.
                onSelect: () =>
                    reshape(widget.id, { ...make(widget.kind, widget.x, widget.y, widget.w, widget.h), id: widget.id }),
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
            { type: 'separator' },
        ];
        if (widget.kind === 'servers') {
            entries.push({
                type: 'choice',
                label: 'While locked',
                value: widget.privacy ?? 'shown',
                options: [
                    { value: 'shown', label: 'Show everything', icon: 'eye' },
                    { value: 'addresses', label: 'Hide addresses', icon: 'servers' },
                    { value: 'hidden', label: 'Hide everything', icon: 'lock' },
                    { value: 'addresses_always', label: 'Hide addresses, unlocked too', icon: 'close' },
                ],
                onChange: (privacy) =>
                    change(widget.id, { privacy: privacy === 'shown' ? null : (privacy as Privacy) }),
            });
        } else if (!nothingToHide.includes(widget.kind)) {
            entries.push({
                type: 'check',
                label: 'Hide while locked',
                icon: 'lock',
                checked: widget.privacy === 'hidden',
                onChange: (hide) => change(widget.id, { privacy: hide ? 'hidden' : null }),
            });
        }
        if (!meta.untitled) {
            entries.push({
                type: 'check',
                label: 'Show title',
                icon: 'tag',
                checked: widget.title,
                onChange: (title) => change(widget.id, { title }),
            });
        }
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
            if (widget.scope !== 'panel') {
                const names = Object.keys(engines) as Engine[];
                // With none picked the widget follows the account's setting, so that one shows as chosen.
                const fromSettings = names.find((key) => engines[key].url === props.searchUrl);
                entries.push({
                    type: 'choice',
                    label: 'Web engine',
                    value: widget.engine ?? fromSettings ?? '',
                    options: names.map((key) => ({
                        value: key,
                        label: engines[key].label,
                        icon: { src: `/search-engines/${key}/icon`, fallback: 'search' } satisfies MenuIcon,
                    })),
                    onChange: (engine) => change(widget.id, { engine: engine as Engine }),
                });
            }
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
                {
                    type: 'choice',
                    label: 'Groups',
                    value: widget.separators ? 'separators' : 'titles',
                    options: [
                        { value: 'titles', label: 'Named', icon: 'tag' },
                        { value: 'separators', label: 'Separators only', icon: 'menu' },
                    ],
                    onChange: (groups) => change(widget.id, { separators: groups === 'separators' }),
                },
            );
        } else if (widget.kind === 'clock') {
            entries.push(
                {
                    type: 'check',
                    label: 'Show seconds',
                    icon: 'clock',
                    checked: widget.seconds,
                    onChange: (seconds) => change(widget.id, { seconds }),
                },
                {
                    type: 'check',
                    label: 'Show date',
                    icon: 'note',
                    checked: widget.date,
                    onChange: (date) => change(widget.id, { date }),
                },
                {
                    type: 'choice',
                    label: 'Time format',
                    value: widget.hours,
                    options: [
                        { value: 'auto', label: 'From your browser', icon: 'settings' },
                        { value: '24', label: '24-hour', icon: 'clock' },
                        { value: '12', label: '12-hour', icon: 'clock' },
                    ],
                    onChange: (hours) => change(widget.id, { hours: hours as ClockHours }),
                },
                {
                    type: 'choice',
                    label: 'Greeting',
                    value: widget.greeting,
                    options: [
                        { value: 'time', label: 'By time of day', icon: 'light' },
                        { value: 'custom', label: 'Your own', icon: 'user' },
                        { value: 'off', label: 'None', icon: 'close' },
                    ],
                    // "Your own" with nothing written yet opens the editor; saving it there picks the mode.
                    onChange: (greeting) =>
                        greeting === 'custom' && widget.greetings.trim() === ''
                            ? edit(widget.id, 'greetings')
                            : change(widget.id, { greeting: greeting as GreetingMode }),
                },
                { type: 'separator' },
                {
                    type: 'item',
                    label: 'Edit greetings…',
                    icon: 'note',
                    onSelect: () => edit(widget.id, 'greetings'),
                },
            );
        } else if (widget.kind === 'servers') {
            entries.push(
                {
                    type: 'choice',
                    label: 'Order',
                    value: widget.sort,
                    options: [
                        { value: 'name', label: 'A to Z', icon: 'sort' },
                        { value: 'recent', label: 'Newest first', icon: 'down' },
                        { value: 'oldest', label: 'Oldest first', icon: 'up' },
                        { value: 'custom', label: 'Your own', icon: 'grip' },
                    ],
                    // "Your own" with nothing arranged yet opens the list; saving it there picks the order.
                    onChange: (sort) =>
                        sort === 'custom' && widget.order.length === 0 && (props.servers?.length ?? 0) > 1
                            ? edit(widget.id, 'order')
                            : change(widget.id, { sort: sort as ServerSort }),
                },
                { type: 'separator' },
                {
                    type: 'item',
                    label: 'Arrange servers…',
                    icon: 'settings',
                    disabled: (props.servers?.length ?? 0) < 2,
                    hint: (props.servers?.length ?? 0) < 2 ? 'needs two' : undefined,
                    onSelect: () => edit(widget.id, 'order'),
                },
            );
        }
        return { title: meta.title, about: meta.about, entries };
    };

    const addMenu = (
        cell: { x: number; y: number } | null,
    ): { title: string; about?: string; entries: MenuEntry[] } => {
        const offered = (Object.keys(catalog) as Kind[]).filter((kind) => !catalog[kind].retired);
        const room = (kind: Kind) =>
            freeSpot(layout, [{ w: catalog[kind].limits.min[0], h: catalog[kind].limits.min[1] }], GAP) !== null;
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

    const edited = editing ? find(editing.widget) : null;
    // The menu item that opened the dialog is gone by now, so focus goes back to the widget itself.
    const closeEditing = () => {
        const id = editing?.widget;
        setEditing(null);
        requestAnimationFrame(() => {
            document.querySelector<HTMLElement>(`[data-widget="${CSS.escape(id ?? '')}"]`)?.focus();
        });
    };

    const menuTarget = menu && 'widget' in menu.target ? find(menu.target.widget) : null;
    const openMenu = menu
        ? 'widget' in menu.target
            ? menuTarget && widgetMenu(menuTarget)
            : addMenu(menu.target.cell)
        : null;

    // Only while locked; the server has already left out what a hidden widget would show.
    const hides = (widget: Placed) => !unlocked && widget.privacy === 'hidden';
    // The server's rule for what a locked page gets (HomeWidget::reveals), so what an unlock
    // that just ran out showed goes away now, not only once the page has reloaded.
    const reveals = (kinds: Kind[]) => {
        const showing = saved.filter((widget) => kinds.includes(widget.kind));
        return unlocked || showing.length === 0 || showing.some((widget) => widget.privacy !== 'hidden');
    };

    const body = (widget: Placed): ReactNode => {
        const hidden = (
            <HiddenWidget
                title={metaOf(widget).title}
                caption={statKinds.includes(widget.kind)}
                bar={metaOf(widget) === bar}
            />
        );
        if (hides(widget)) {
            return hidden;
        }
        switch (widget.kind) {
            case 'search':
                return (
                    <SearchWidget
                        searchUrl={props.searchUrl}
                        scope={widget.scope ?? 'both'}
                        engine={widget.engine}
                        bookmarks={(reveals(['bookmarks']) && props.bookmarks) || []}
                        services={(reveals(['services']) && props.services) || []}
                        autoFocus={widget.id === firstSearch}
                        preview={customizing}
                        plain={!widget.background}
                    />
                );
            case 'bookmarks':
                return !props.bookmarks ? (
                    hidden
                ) : (
                    <BookmarksWidget
                        bookmarks={props.bookmarks}
                        source={widget.source ?? 'both'}
                        minimal={widget.style === 'minimal'}
                        separators={widget.separators}
                        editable={!customizing}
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
                return props.deployments ? <DeploymentsWidget deployments={props.deployments} /> : hidden;
            case 'clock':
                return (
                    <ClockWidget
                        greeting={widget.greeting}
                        greetings={widget.greetings}
                        hours={widget.hours}
                        seconds={widget.seconds}
                        date={widget.date}
                    />
                );
            case 'services':
                return props.services ? (
                    <ServicesWidget services={props.services} error={props.servicesError} />
                ) : (
                    hidden
                );
            case 'machine':
                return props.host ? <MachineWidget host={props.host} /> : hidden;
            case 'servers':
                return props.servers ? (
                    <ServersWidget
                        servers={props.servers}
                        sort={widget.sort}
                        order={widget.order}
                        addresses={
                            widget.privacy !== 'addresses_always' && (unlocked || widget.privacy !== 'addresses')
                        }
                    />
                ) : (
                    hidden
                );
            case 'notes':
                return props.noteHidden ? hidden : <NotesWidget note={props.note} preview={customizing} />;
            case 'panels':
                return props.panels ? <PanelsWidget panels={props.panels} /> : hidden;
            case 'overview':
                return <OverviewWidget overview={props.overview} />;
        }
    };

    // Out of customize mode the page shows what is saved; a draft waits for the next unlock.
    const shownLayout = customizing ? layout : saved;
    // Below the grid breakpoint the page is too narrow for fractions, so widgets stack in reading order.
    const reading = [...shownLayout].sort((a, b) => a.y - b.y || a.x - b.x);
    const ordered = grid ? shownLayout : reading;
    const firstSearch = reading.find((w) => w.kind === 'search')?.id;
    // The hub's own services, unless every widget that shows their status is hidden while locked.
    const running = reveals(['status', 'overview']) ? props.overview.running : undefined;
    const total = reveals(['projects', 'service_counts', 'status', 'overview']) ? props.overview.services : undefined;

    return (
        <AppLayout title={customizing ? 'Customize' : 'Home'}>
            <div className="flex flex-col gap-4">
                <header className="flex w-full flex-col gap-x-6 gap-y-3 md:flex-row md:items-center md:justify-between">
                    {customizing ? (
                        <div className="min-w-0 flex-1 space-y-1">
                            <h1 className="text-2xl font-semibold tracking-tight">Customize start page</h1>
                            <p className="max-w-prose text-sm text-fg-muted">
                                {grid
                                    ? 'Drag a widget from anywhere to move it and pull a corner to resize. Right-click a widget for its options, or an empty spot to add one.'
                                    : 'Use a widget’s menu for its options. On a wider screen you can also move and resize widgets.'}
                            </p>
                        </div>
                    ) : (
                        <div className="min-w-0 space-y-1">
                            <h1 className="text-2xl font-semibold tracking-tight">
                                Welcome back{auth ? `, ${auth.name.split(' ')[0]}` : ''}
                            </h1>
                            <p className="text-sm text-fg-muted">
                                <ServerTime clock={props.serverTime} />
                                {running !== undefined && total !== undefined && total > 0 && (
                                    <>
                                        {' · '}
                                        {running} of {total} services healthy
                                        {props.overview.asOf && (
                                            <>
                                                , as of <Time value={props.overview.asOf} />
                                            </>
                                        )}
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
                                <Button variant="ghost" type="button" onClick={cancel}>
                                    Cancel
                                </Button>
                                <Button
                                    type="button"
                                    onClick={commit}
                                    disabled={saving}
                                    reason={changed ? null : 'No changes to save yet'}
                                >
                                    Save
                                </Button>
                            </>
                        ) : (
                            <Button
                                variant="ghost"
                                type="button"
                                icon={unlocked ? 'grid' : 'lock'}
                                aria-haspopup={unlocked ? undefined : 'dialog'}
                                title={unlocked ? undefined : 'Customizing needs full access'}
                                onClick={(event) => askToCustomize(event.currentTarget)}
                            >
                                Customize
                            </Button>
                        )}
                    </div>
                </header>

                {/* The grid's padding hangs outside the column, so the widgets' outer edges line up with the header's. */}
                <div
                    ref={frame}
                    className={grid ? 'flex' : undefined}
                    style={grid ? { marginInline: BLEED - PAD } : undefined}
                >
                    <div
                        ref={canvas}
                        tabIndex={customizing && grid ? 0 : undefined}
                        aria-label={customizing && grid ? 'Start page grid. Press Enter to add a widget.' : undefined}
                        onKeyDown={(event) => {
                            if (customizing && event.target === event.currentTarget && event.key === 'Enter') {
                                event.preventDefault();
                                setMenu({ anchor: event.currentTarget, target: { cell: null } });
                            }
                        }}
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
                        className={
                            grid
                                ? 'relative shrink-0 touch-none rounded-2xl focus-visible:outline-2 focus-visible:outline-fg/30'
                                : 'flex flex-col gap-4 pb-8'
                        }
                        style={
                            grid
                                ? {
                                      width: COLUMNS * cell.w + 2 * PAD,
                                      height: ROWS * cell.h + 2 * PAD,
                                      // A dot on every cell corner, as on the design's customize board.
                                      backgroundImage: customizing
                                          ? 'radial-gradient(circle, color-mix(in oklab, var(--fg) 30%, transparent) 1.6px, transparent 2.2px)'
                                          : undefined,
                                      backgroundSize: `${cell.w}px ${cell.h}px`,
                                      backgroundPosition: `${PAD - cell.w / 2}px ${PAD - cell.h / 2}px`,
                                  }
                                : undefined
                        }
                    >
                        {ordered.map((widget) => {
                            const meta = metaOf(widget);
                            const dragging = draft?.id === widget.id;
                            const shown = dragging ? draft : widget;
                            const blocked = dragging && collides(draft);
                            // Search draws its own field; everything else, the bookmarks bar too, sits in a card unless its background is off.
                            const boxed = widget.background && widget.kind !== 'search';
                            // A widget with no card still needs an edge while it is being arranged.
                            // Without its card a widget still covers the dots while customizing; all but search also get a dashed edge.
                            const covered = customizing && !widget.background;
                            const outlined = covered && widget.kind !== 'search';

                            return (
                                <section
                                    key={widget.id}
                                    data-widget={widget.id}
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
                                        // Isolated, so the corner handles can sit behind the card and show only at its corners.
                                        'isolate flex min-w-0 flex-col rounded-2xl',
                                        grid ? 'absolute' : 'relative',
                                        customizing &&
                                            'select-none focus-visible:outline-2 focus-visible:outline-fg/40',
                                        customizing &&
                                            grid &&
                                            (widget.lock ? 'cursor-default' : 'cursor-grab active:cursor-grabbing'),
                                        selected === widget.id && 'outline-2 outline-fg/25',
                                        blocked && 'outline-2 outline-danger',
                                        dragging && 'z-10',
                                        // The search results drop over the widgets below.
                                        'focus-within:z-20',
                                    )}
                                    style={
                                        grid
                                            ? {
                                                  left: PAD + shown.x * cell.w - BLEED,
                                                  top: PAD + shown.y * cell.h - BLEED,
                                                  width: shown.w * cell.w + 2 * BLEED,
                                                  height: shown.h * cell.h + 2 * BLEED,
                                              }
                                            : meta.bare
                                              ? undefined
                                              : { maxHeight: '32rem' }
                                    }
                                >
                                    <div
                                        className={cn(
                                            'flex min-h-0 flex-1 flex-col',
                                            // Without an edge of its own the text begins in the corner, which would be cut round.
                                            (boxed || covered) && 'rounded-2xl',
                                            boxed && 'card',
                                            outlined && 'border border-dashed border-line-strong p-4',
                                            meta.bare && (boxed || outlined) && 'justify-center px-2 py-0',
                                            customizing && 'pointer-events-none',
                                            dragging && 'shadow-lg',
                                            !grid && !meta.bare && 'overflow-y-auto',
                                        )}
                                        // The card's tint over the page colour, so neither the dots nor the handles show through.
                                        style={
                                            boxed
                                                ? { background: opaque }
                                                : covered
                                                  ? { background: 'var(--panel)' }
                                                  : undefined
                                        }
                                    >
                                        <TitleShown value={widget.title}>{body(widget)}</TitleShown>
                                    </div>
                                    {customizing && (widget.lock || widget.privacy) && (
                                        <span className="absolute top-2 right-2 flex gap-1">
                                            {widget.privacy && (
                                                <span
                                                    title={privacyLabels[widget.privacy]}
                                                    className="flex size-6 items-center justify-center rounded-full border border-privilege/40 bg-panel text-privilege-ink"
                                                >
                                                    <Icon name="eye" size={12} />
                                                    <span className="sr-only">{privacyLabels[widget.privacy]}</span>
                                                </span>
                                            )}
                                            {widget.lock && (
                                                <span
                                                    title="Locked"
                                                    className="flex size-6 items-center justify-center rounded-full border border-line-strong bg-panel text-fg-muted"
                                                >
                                                    <Icon name="lock" size={12} />
                                                    <span className="sr-only">Locked</span>
                                                </span>
                                            )}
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
                                                    'absolute -z-10 size-4 rounded-[4px] bg-fg/50',
                                                    className,
                                                )}
                                            />
                                        ))}
                                </section>
                            );
                        })}
                    </div>
                </div>
            </div>

            {openMenu && menu && (
                <WidgetMenu
                    anchor={menu.anchor}
                    title={openMenu.title}
                    about={openMenu.about}
                    entries={openMenu.entries}
                    onClose={() => setMenu(null)}
                />
            )}
            <GreetingsDialog
                open={editing?.what === 'greetings' && !!edited}
                greetings={edited?.greetings ?? ''}
                onSave={(greetings) =>
                    edited &&
                    change(edited.id, {
                        greetings,
                        // Writing some picks them; clearing them all falls back from "Your own" only.
                        greeting: greetings ? 'custom' : edited.greeting === 'custom' ? 'time' : edited.greeting,
                    })
                }
                onClose={closeEditing}
            />
            <OrderDialog
                open={editing?.what === 'order' && !!edited}
                servers={edited ? sortServers(props.servers ?? [], edited.sort, edited.order) : []}
                onSave={(order) => edited && change(edited.id, { order, sort: 'custom' })}
                onClose={closeEditing}
            />
        </AppLayout>
    );
}

// Twins of the limits on `greetings` and `order` in src/models/home_widget.rs.
const LONGEST_GREETINGS = 1000;
const LONGEST_ORDER = 500;

function GreetingsDialog({
    open,
    greetings,
    onSave,
    onClose,
}: {
    open: boolean;
    greetings: string;
    onSave: (greetings: string) => void;
    onClose: () => void;
}) {
    const [text, setText] = useState(greetings);
    const field = useRef<HTMLTextAreaElement>(null);
    const { auth } = usePage<SharedProps>().props;

    /** Puts a placeholder where the cursor is and hands the keyboard back to the text. */
    const insert = (placeholder: string) => {
        const area = field.current;
        const start = area?.selectionStart ?? text.length;
        const end = area?.selectionEnd ?? text.length;
        const next = (text.slice(0, start) + placeholder + text.slice(end)).slice(0, LONGEST_GREETINGS);
        setText(next);
        requestAnimationFrame(() => {
            const cursor = Math.min(start + placeholder.length, next.length);
            area?.focus();
            area?.setSelectionRange(cursor, cursor);
        });
    };

    useEffect(() => {
        if (open) {
            setText(greetings);
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [open]);

    const lines = text
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean);

    return (
        <Dialog open={open} onClose={onClose} title="Greetings">
            <form
                className="space-y-4"
                onSubmit={(event) => {
                    event.preventDefault();
                    onSave(lines.join('\n').slice(0, LONGEST_GREETINGS));
                    onClose();
                }}
            >
                <label className="block space-y-1.5">
                    <span className="text-sm font-medium">One greeting per line</span>
                    <textarea
                        ref={field}
                        className="input min-h-32 resize-y py-2"
                        data-autofocus
                        rows={5}
                        maxLength={LONGEST_GREETINGS}
                        placeholder={'Welcome back, {first_name}\nHello, {full_name}'}
                        value={text}
                        onChange={(event) => setText(event.target.value)}
                    />
                    <span className="block text-xs text-fg-muted">
                        The clock shows one of them, picked each time the page opens. With none it greets by time of
                        day.
                    </span>
                </label>
                <div className="space-y-1.5">
                    <div className="text-sm font-medium">Placeholders</div>
                    <div className="flex flex-wrap gap-1.5">
                        {greetingFields.map((field) => (
                            <button
                                key={field}
                                type="button"
                                className="tap rounded-md border border-line px-1.5 py-0.5 font-code text-xs text-fg-muted hover:bg-hover hover:text-fg"
                                aria-label={`Insert {${field}}`}
                                onClick={() => insert(`{${field}}`)}
                            >
                                {`{${field}}`}
                            </button>
                        ))}
                    </div>
                    {lines.length > 0 && (
                        <p className="truncate text-xs text-fg-muted">
                            Reads as: <span className="text-fg">{fillGreeting(lines[0], auth)}</span>
                        </p>
                    )}
                </div>
                <div className="flex justify-end gap-2 pt-1">
                    <Button type="button" variant="ghost" onClick={onClose}>
                        Cancel
                    </Button>
                    <Button>Done</Button>
                </div>
            </form>
        </Dialog>
    );
}

function OrderDialog({
    open,
    servers,
    onSave,
    onClose,
}: {
    open: boolean;
    servers: ServerRow[];
    onSave: (order: string[]) => void;
    onClose: () => void;
}) {
    const [rows, setRows] = useState(servers);
    const [said, setSaid] = useState('');

    useEffect(() => {
        if (open) {
            setRows(servers);
            setSaid('');
        }
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [open]);

    const move = (index: number, by: -1 | 1) => {
        const next = [...rows];
        [next[index], next[index + by]] = [next[index + by], next[index]];
        setRows(next);
        setSaid(`${rows[index].name} is now ${index + by + 1} of ${rows.length}`);
    };

    return (
        <Dialog open={open} onClose={onClose} title="Arrange servers">
            <form
                className="space-y-4"
                onSubmit={(event) => {
                    event.preventDefault();
                    onSave(rows.slice(0, LONGEST_ORDER).map((server) => server.uuid));
                    onClose();
                }}
            >
                <ol className="max-h-80 space-y-1 overflow-y-auto">
                    {rows.map((server, index) => (
                        <li
                            key={server.uuid}
                            className="flex items-center gap-2 rounded-lg bg-surface-2 py-1 pr-1 pl-3"
                        >
                            <span className="w-5 shrink-0 text-xs text-fg-muted tabular-nums">{index + 1}</span>
                            <span className="min-w-0 flex-1 truncate text-sm">{server.name}</span>
                            <Button
                                type="button"
                                variant="ghost"
                                size="sm"
                                icon="up"
                                aria-label={`Move ${server.name} up`}
                                // Stays focusable at the ends, so the keyboard doesn't lose its place after a move.
                                reason={index === 0 ? 'Already first' : null}
                                onClick={() => move(index, -1)}
                            />
                            <Button
                                type="button"
                                variant="ghost"
                                size="sm"
                                icon="down"
                                aria-label={`Move ${server.name} down`}
                                data-autofocus={index === 0 ? true : undefined}
                                reason={index === rows.length - 1 ? 'Already last' : null}
                                onClick={() => move(index, 1)}
                            />
                        </li>
                    ))}
                </ol>
                <p className="text-xs text-fg-muted">A server you add later goes to the end.</p>
                <p className="sr-only" aria-live="polite">
                    {said}
                </p>
                <div className="flex justify-end gap-2 pt-1">
                    <Button type="button" variant="ghost" onClick={onClose}>
                        Cancel
                    </Button>
                    <Button>Done</Button>
                </div>
            </form>
        </Dialog>
    );
}

/** Each account's unsaved layout sits under this key and its user id. */
const DRAFT = 'rizzy:home-draft';

function readDraft(key: string): Widget[] | null {
    try {
        const raw = typeof window === 'undefined' ? null : window.localStorage.getItem(key);
        const draft: unknown = raw ? JSON.parse(raw) : null;
        return Array.isArray(draft) ? (draft as Widget[]) : null;
    } catch {
        return null;
    }
}

function writeDraft(key: string, widgets: Widget[] | null) {
    try {
        if (widgets) {
            window.localStorage.setItem(key, JSON.stringify(widgets));
        } else {
            window.localStorage.removeItem(key);
        }
    } catch {
        // Private mode or a full store: the draft just won't outlive the page.
    }
}

/**
 * The hub's clock in the hub's zone. Read once from the server, then advanced by the browser's
 * own clock from that offset; only this line re-renders each second.
 */
function ServerTime({ clock }: { clock: Props['serverTime'] }) {
    const [skew] = useState(() => clock.at - Date.now());
    const [now, setNow] = useState(() => Date.now() + skew);

    useEffect(() => {
        let timer = 0;
        const tick = () => {
            const current = Date.now() + skew;
            setNow(current);
            timer = window.setTimeout(tick, 1000 - (current % 1000));
        };
        tick();
        return () => window.clearTimeout(timer);
    }, [skew]);

    return (
        <>
            Server time{' '}
            <time dateTime={new Date(now).toISOString()} className="font-code text-fg-muted tabular-nums">
                {serverClock(now, clock)}
            </time>{' '}
            {clock.label}
        </>
    );
}

function serverClock(at: number, { zone, offset }: Props['serverTime']): string {
    const options: Intl.DateTimeFormatOptions = {
        hour: '2-digit',
        minute: '2-digit',
        second: '2-digit',
        hourCycle: 'h23',
    };
    try {
        if (zone) {
            return new Intl.DateTimeFormat('en-GB', { ...options, timeZone: zone }).format(at);
        }
    } catch {
        // A zone this browser doesn't know: fall back to the offset the server sent.
    }
    return new Intl.DateTimeFormat('en-GB', { ...options, timeZone: 'UTC' }).format(at + offset * 1000);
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

/**
 * Cells fill the page's width and keep the height a square cell would have, so the grid spans the
 * same column as every other page and the whole board still shows without scrolling, down to `LEAST`.
 */
function useCellSize(
    frame: React.RefObject<HTMLDivElement | null>,
    grid: boolean,
    customizing: boolean,
): { w: number; h: number } {
    const [cell, setCell] = useState({ w: 20, h: 20 });
    useLayoutEffect(() => {
        const box = frame.current;
        if (!grid || !box) {
            return;
        }
        const measure = () => {
            const top = box.getBoundingClientRect().top + window.scrollY;
            const byWidth = (box.clientWidth - 2 * PAD) / COLUMNS;
            const byHeight = (window.innerHeight - top - 24 - 2 * PAD) / ROWS;
            const least = LEAST * parseFloat(getComputedStyle(document.documentElement).fontSize);
            const quarter = (n: number) => Math.max(least, Math.floor(n * 4) / 4);
            const next = { w: Math.max(12, byWidth), h: quarter(Math.min(byWidth, byHeight)) };
            setCell((was) => (was.w === next.w && was.h === next.h ? was : next));
        };
        measure();
        const observer = new ResizeObserver(measure);
        observer.observe(box);
        window.addEventListener('resize', measure);
        return () => {
            observer.disconnect();
            window.removeEventListener('resize', measure);
        };
    }, [frame, grid, customizing]);
    return cell;
}
