import { router, usePage } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import Dialog from '@/components/ui/Dialog';
import EntityIcon from '@/components/ui/EntityIcon';
import Icon from '@/components/ui/Icon';
import OptionList from '@/components/ui/OptionList';
import SearchField from '@/components/ui/SearchField';
import { appHits, pages, search, summaryThatAnswers, useNamed } from '@/lib/search';
import { isSearchKey } from '@/lib/searchKey';
import { requestUnlock, useUnlocked } from '@/lib/unlock';
import { useOptions } from '@/lib/useOptions';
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
            if (!isSearchKey(event)) return;
            // On Home it is the page's own search that answers (`pages/Home`).
            if (document.querySelector('[data-home-search]:not(:disabled)')) return;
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
                className="search mb-2 cursor-pointer text-fg-muted hover:bg-hover hover:text-fg active:bg-surface-2 active:duration-(--motion-exit)"
            >
                <Icon name="search" className="text-fg-subtle" />
                Search
                <kbd aria-hidden className="ml-auto font-sans text-xs pointer-coarse:hidden">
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
    const hits = search([...named, ...pages, ...appHits(apps)], typed, 30);

    const go = (index: number) => {
        const hit = hits[index];
        if (!hit) return;
        onGo();
        router.visit(hit.href);
    };
    const parts = useOptions({ count: hits.length, onPick: go, initial: 0 });

    return (
        <form
            role="search"
            className="space-y-3"
            onSubmit={(event) => {
                event.preventDefault();
                go(parts.active);
            }}
        >
            <SearchField
                {...parts.inputProps}
                label="Search the hub"
                placeholder="A service, project, server, host or page"
                value={typed}
                onChange={(text) => {
                    setTyped(text);
                    parts.setActive(0);
                }}
            />
            {/* One height, so the dialog keeps its place while the results change. */}
            <OptionList
                className="-mx-2 h-80 max-h-[50vh] overflow-y-auto"
                label="Results"
                parts={parts}
                options={hits.map((hit) => {
                    const summary = summaryThatAnswers(hit, typed);
                    return {
                        key: `${hit.href} ${hit.title}`,
                        content: (
                            <>
                                <EntityIcon
                                    icon={hit.look?.icon}
                                    color={hit.look?.color}
                                    fallback={hit.icon}
                                    className={hit.look?.color ? undefined : 'text-fg-muted'}
                                />
                                <span className="min-w-0">
                                    <span className="block truncate font-medium">{hit.title}</span>
                                    <span className="block truncate text-xs text-fg-muted">{hit.sub}</span>
                                    {summary && (
                                        <span className="mt-0.5 block text-xs wrap-anywhere text-fg-muted">
                                            {summary}
                                        </span>
                                    )}
                                </span>
                            </>
                        ),
                    };
                })}
                empty={typed.trim() ? 'Nothing in the hub has that name.' : 'Type a part of a name or an address.'}
            />
            <p role="status" className="sr-only">
                {typed.trim() && `${hits.length} ${hits.length === 1 ? 'result' : 'results'}`}
            </p>
        </form>
    );
}
