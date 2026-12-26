import { router, usePage } from '@inertiajs/react';
import { useEffect, useId, useState } from 'react';

import Dialog from '@/components/ui/Dialog';
import Icon from '@/components/ui/Icon';
import { appHits, pages, search, useNamed } from '@/lib/search';
import { requestUnlock, useUnlocked } from '@/lib/unlock';
import { cn } from '@/lib/utils';
import type { SharedProps } from '@/types';

const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);

/** The unlock dialog closes first, and gives the focus back, or it would take it from the search. */
const UNLOCKED = 150;

/** The sidebar's search, which Ctrl+K opens from any page: everything in the hub that has a name. */
export default function PanelSearch() {
    const unlocked = useUnlocked();
    const [open, setOpen] = useState<'button' | 'keys' | null>(null);

    useEffect(() => {
        const press = (event: KeyboardEvent) => {
            if (
                event.key.toLowerCase() !== 'k' ||
                !(event.ctrlKey || event.metaKey) ||
                event.shiftKey ||
                event.altKey
            ) {
                return;
            }
            // A dialog in use keeps the keyboard, and Ctrl+K belongs to a terminal while someone types in one.
            const busy = document.querySelector('[role="dialog"]:not(aside), [role="alertdialog"]');
            if (busy || document.activeElement?.closest('.xterm')) return;
            event.preventDefault();
            if (unlocked) setOpen('keys');
            else requestUnlock(undefined, null, () => setTimeout(() => setOpen('keys'), UNLOCKED));
        };
        window.addEventListener('keydown', press);
        return () => window.removeEventListener('keydown', press);
    }, [unlocked]);

    return (
        <>
            <button
                type="button"
                aria-haspopup="dialog"
                aria-keyshortcuts="Control+K Meta+K"
                onClick={(event) =>
                    unlocked
                        ? setOpen('button')
                        : requestUnlock(undefined, event.currentTarget, () =>
                              setTimeout(() => setOpen('button'), UNLOCKED),
                          )
                }
                className="mb-2 flex min-h-9 w-full items-center gap-2.5 rounded-[calc(var(--radius)*1.25)] border border-line-strong px-2.5 py-1 text-sm/6 text-fg-muted hover:bg-hover hover:text-fg active:bg-surface-2 active:duration-(--motion-exit) pointer-coarse:min-h-11"
            >
                <Icon name="search" />
                Search
                <kbd aria-hidden className="ml-auto font-sans text-xs text-fg-muted pointer-coarse:hidden">
                    {isMac ? '⌘K' : 'Ctrl K'}
                </kbd>
            </button>
            <Dialog
                open={open !== null && unlocked}
                onClose={() => setOpen(null)}
                title="Search"
                instant={open === 'keys'}
            >
                <Finder onGo={() => setOpen(null)} />
            </Dialog>
        </>
    );
}

function Finder({ onGo }: { onGo: () => void }) {
    const { apps } = usePage<SharedProps>().props;
    const named = useNamed(true);
    const [typed, setTyped] = useState('');
    const [active, setActive] = useState(0);
    const id = useId();
    const hits = search([...named, ...pages, ...appHits(apps)], typed, 30);
    const at = Math.min(active, hits.length - 1);

    useEffect(() => {
        document.getElementById(`${id}-${at}`)?.scrollIntoView({ block: 'nearest' });
    }, [id, at]);

    const go = (index: number) => {
        const hit = hits[index];
        if (!hit) return;
        onGo();
        router.visit(hit.href);
    };

    return (
        <form
            role="search"
            className="space-y-3"
            onSubmit={(event) => {
                event.preventDefault();
                go(at);
            }}
        >
            <input
                type="search"
                role="combobox"
                aria-label="Search the hub"
                aria-expanded={hits.length > 0}
                aria-controls={id}
                aria-activedescendant={hits.length > 0 ? `${id}-${at}` : undefined}
                aria-autocomplete="list"
                autoComplete="off"
                placeholder="A service, project, server, host or page"
                className="input pointer-coarse:text-base [&::-webkit-search-cancel-button]:hidden"
                value={typed}
                onChange={(event) => {
                    setTyped(event.target.value);
                    setActive(0);
                }}
                onKeyDown={(event) => {
                    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
                    event.preventDefault();
                    const step = event.key === 'ArrowDown' ? 1 : -1;
                    setActive((at + step + hits.length) % Math.max(hits.length, 1));
                }}
            />
            {/* One height, so the dialog keeps its place while the results change. */}
            <div className="-mx-2 h-80 max-h-[50vh] overflow-y-auto">
                <div id={id} role="listbox" aria-label="Results">
                    {hits.map((hit, index) => (
                        <div
                            key={`${hit.href} ${hit.title}`}
                            id={`${id}-${index}`}
                            role="option"
                            aria-selected={index === at}
                            // The field keeps the focus.
                            onMouseDown={(event) => event.preventDefault()}
                            onMouseMove={() => index !== at && setActive(index)}
                            onClick={() => go(index)}
                            className={cn(
                                'flex min-h-11 cursor-default items-center gap-3 rounded-lg px-2.5 py-1 text-sm',
                                index === at && 'bg-hover',
                            )}
                        >
                            <Icon name={hit.icon} className="shrink-0 text-fg-muted" />
                            <span className="min-w-0">
                                <span className="block truncate font-medium">{hit.title}</span>
                                <span className="block truncate text-xs text-fg-muted">{hit.sub}</span>
                            </span>
                        </div>
                    ))}
                </div>
                {hits.length === 0 && (
                    <p className="px-2.5 py-2 text-sm text-fg-muted">
                        {typed.trim() ? 'Nothing in the hub has that name.' : 'Type a part of a name or an address.'}
                    </p>
                )}
            </div>
            <p role="status" className="sr-only">
                {typed.trim() && `${hits.length} ${hits.length === 1 ? 'result' : 'results'}`}
            </p>
        </form>
    );
}
