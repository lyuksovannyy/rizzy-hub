import { router, usePoll } from '@inertiajs/react';
import { useEffect, useState } from 'react';
import type { ReactNode } from 'react';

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
type Size = 'small' | 'medium' | 'large';

// A type alias, not an interface, so Inertia accepts it as request data.
type Widget = {
    kind: Kind;
    size: Size;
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

const catalog: Record<Kind, { title: string; icon: IconName; framed: boolean }> = {
    search: { title: 'Search', icon: 'search', framed: false },
    clock: { title: 'Clock', icon: 'clock', framed: true },
    overview: { title: 'Overview', icon: 'projects', framed: true },
    deployments: { title: 'Recent deployments', icon: 'activity', framed: true },
    services: { title: 'Services', icon: 'containers', framed: true },
    bookmarks: { title: 'Bookmarks', icon: 'bookmark', framed: true },
    machine: { title: 'This machine', icon: 'activity', framed: true },
    servers: { title: 'Servers', icon: 'servers', framed: true },
    notes: { title: 'Notes', icon: 'note', framed: true },
    panels: { title: 'Panels', icon: 'grid', framed: true },
};

const spans: Record<Size, string> = {
    small: 'md:col-span-3 xl:col-span-2',
    medium: 'md:col-span-3 xl:col-span-4',
    large: 'md:col-span-6',
};

const sizes: Size[] = ['small', 'medium', 'large'];

export default function Home(props: Props) {
    const [customizing, setCustomizing] = useState(false);
    const [layout, setLayout] = useState<Widget[]>(props.widgets);
    const [dragged, setDragged] = useState<number | null>(null);

    // Live numbers while the page is open; paused while rearranging so nothing jumps.
    const { start, stop } = usePoll(30_000, {
        only: ['host', 'servers', 'services', 'servicesError', 'overview', 'deployments'],
    });
    useEffect(() => (customizing ? stop() : start()), [customizing, start, stop]);

    const save = (next: Widget[]) => {
        setLayout(next);
        router.put(
            '/home/widgets',
            { widgets: next },
            { preserveScroll: true, preserveState: true, only: ['widgets'] },
        );
    };
    const move = (from: number, to: number) => {
        if (to < 0 || to >= layout.length || from === to) {
            return;
        }
        const next = [...layout];
        const [widget] = next.splice(from, 1);
        next.splice(to, 0, widget);
        save(next);
    };
    const hidden = (Object.keys(catalog) as Kind[]).filter((kind) => !layout.some((w) => w.kind === kind));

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

    return (
        <AppLayout title="Home">
            {/* The start page leads with its widgets, not a title bar; the heading is for screen readers. */}
            <h1 className="sr-only">Home</h1>
            <div className="flex items-center justify-end gap-2">
                {customizing && (
                    <span className="mr-auto text-sm text-fg-muted">
                        Drag widgets to reorder, change their width, or add and remove them.
                    </span>
                )}
                <Button
                    variant={customizing ? 'primary' : 'ghost'}
                    icon={customizing ? 'check' : 'settings'}
                    onClick={() => setCustomizing(!customizing)}
                >
                    {customizing ? 'Done' : 'Customize'}
                </Button>
            </div>

            {customizing && hidden.length > 0 && (
                <div className="flex animate-enter flex-wrap items-center gap-2 rounded-xl border border-dashed border-line-strong p-3">
                    <span className="text-sm text-fg-muted">Add:</span>
                    {hidden.map((kind) => (
                        <button
                            key={kind}
                            type="button"
                            onClick={() => save([...layout, { kind, size: kind === 'clock' ? 'small' : 'medium' }])}
                            className="inline-flex items-center gap-1.5 rounded-full border border-line-strong px-3 py-1 text-sm hover:border-accent-ink hover:text-accent-ink"
                        >
                            <Icon name="add" size={14} />
                            {catalog[kind].title}
                        </button>
                    ))}
                </div>
            )}

            <div className="grid grid-cols-1 items-start gap-4 md:grid-flow-row-dense md:grid-cols-6">
                {layout.map((widget, index) => {
                    const meta = catalog[widget.kind];
                    const framed = meta.framed || customizing;

                    return (
                        <section
                            key={widget.kind}
                            aria-label={meta.title}
                            draggable={customizing}
                            onDragStart={() => setDragged(index)}
                            onDragEnd={() => setDragged(null)}
                            onDragOver={(event) => {
                                if (dragged !== null) {
                                    event.preventDefault();
                                }
                            }}
                            onDrop={(event) => {
                                event.preventDefault();
                                if (dragged !== null) {
                                    move(dragged, index);
                                }
                                setDragged(null);
                            }}
                            className={`min-w-0 animate-enter ${spans[widget.size]} ${framed ? 'card space-y-3' : 'self-center'} ${
                                customizing ? 'cursor-grab ring-1 ring-line-strong ring-offset-0' : ''
                            } ${dragged === index ? 'opacity-50' : ''}`}
                            style={{ animationDelay: `${Math.min(index, 8) * 30}ms` }}
                        >
                            {framed && (
                                <header className="flex min-w-0 items-center gap-2">
                                    {customizing && <Icon name="grip" className="text-fg-subtle" />}
                                    <h2 className="label mb-0 flex min-w-0 items-center gap-1.5 truncate">
                                        <Icon name={meta.icon} size={14} />
                                        {meta.title}
                                    </h2>
                                    {customizing && (
                                        <div className="ml-auto flex shrink-0 items-center gap-0.5">
                                            <WidgetButton
                                                label="Move earlier"
                                                icon="up"
                                                onClick={() => move(index, index - 1)}
                                            />
                                            <WidgetButton
                                                label="Move later"
                                                icon="down"
                                                onClick={() => move(index, index + 1)}
                                            />
                                            <WidgetButton
                                                label={`Width: ${widget.size}. Change width.`}
                                                icon="resize"
                                                onClick={() =>
                                                    save(
                                                        layout.map((w, i) =>
                                                            i === index
                                                                ? {
                                                                      ...w,
                                                                      size: sizes[
                                                                          (sizes.indexOf(w.size) + 1) % sizes.length
                                                                      ],
                                                                  }
                                                                : w,
                                                        ),
                                                    )
                                                }
                                            />
                                            {layout.length > 1 && (
                                                <WidgetButton
                                                    label={`Remove ${meta.title}`}
                                                    icon="close"
                                                    onClick={() => save(layout.filter((_, i) => i !== index))}
                                                />
                                            )}
                                        </div>
                                    )}
                                </header>
                            )}
                            {body(widget.kind)}
                        </section>
                    );
                })}
            </div>
        </AppLayout>
    );
}

function WidgetButton({ label, icon, onClick }: { label: string; icon: IconName; onClick: () => void }) {
    return (
        <button
            type="button"
            title={label}
            aria-label={label}
            onClick={onClick}
            className="tap justify-center p-1.5 text-fg-muted hover:bg-surface-2 hover:text-fg"
        >
            <Icon name={icon} size={14} />
        </button>
    );
}
