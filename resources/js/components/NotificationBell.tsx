import { Link } from '@inertiajs/react';
import { useEffect, useState, useSyncExternalStore } from 'react';

import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/base/popover';
import { DropdownMenuItem } from '@/components/ui/base/dropdown-menu';
import Icon from '@/components/ui/Icon';
import Status from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { postJson } from '@/lib/http';
import { POLL_HEADER, useUnlocked } from '@/lib/unlock';
import { cn } from '@/lib/utils';
import type { HubNotification } from '@/types/notifications';

interface Recent {
    unread: number;
    latest: HubNotification[];
}

const EVERY = 60_000;

// Kept outside the bell because the Notifications page marks things as read too.
let recent: Recent | null = null;
let askedAt = 0;
const listeners = new Set<() => void>();

function know(next: Recent | null) {
    recent = next;
    listeners.forEach((listener) => listener());
}

async function ask() {
    askedAt = Date.now();
    try {
        const response = await fetch('/notifications/recent', {
            credentials: 'same-origin',
            headers: { Accept: 'application/json', 'X-Requested-With': 'XMLHttpRequest', [POLL_HEADER]: '1' },
        });
        // A 403 is a session that locked meanwhile: what the bell knew is no longer its to show.
        if (response.ok) {
            know((await response.json()) as Recent);
        } else if (response.status === 401 || response.status === 403) {
            know(null);
        }
    } catch {
        // Offline for a moment; the next round asks again.
    }
}

/** Marks this notification and all older ones as read. */
export async function markRead(through: string) {
    try {
        await postJson('/notifications/reads', { through });
    } catch {
        // They stay unread, which is true.
    }
    await ask();
}

function useRecent(active: boolean): Recent | null {
    const known = useSyncExternalStore(
        (listener) => {
            listeners.add(listener);
            return () => listeners.delete(listener);
        },
        () => recent,
        () => null,
    );

    useEffect(() => {
        if (!active) {
            know(null);
            askedAt = 0;
            return;
        }
        const refresh = () => {
            if (!document.hidden && Date.now() - askedAt >= EVERY) {
                void ask();
            }
        };
        refresh();
        const timer = window.setInterval(refresh, 5_000);
        document.addEventListener('visibilitychange', refresh);

        return () => {
            window.clearInterval(timer);
            document.removeEventListener('visibilitychange', refresh);
        };
    }, [active]);

    return known;
}

/** What went wrong lately. Only while unlocked: the names of servers are private before that. */
export default function NotificationBell() {
    const unlocked = useUnlocked();
    const known = useRecent(unlocked);
    const [open, setOpen] = useState(false);

    if (!unlocked) {
        return null;
    }

    const unread = known?.unread ?? 0;
    const latest = known?.latest ?? [];
    const unlisted = unread - latest.filter((notification) => notification.unread).length;
    const toggle = (next: boolean) => {
        setOpen(next);
        // Closing it marks them, so what is new still looks new while it is open. A mark covers all
        // older ones too, so with more new ones than fit here only the page that lists them sets it.
        if (!next && unread > 0 && unlisted <= 0 && latest[0]) {
            void markRead(latest[0].uuid);
        }
    };

    return (
        <Popover open={open} onOpenChange={toggle}>
            <PopoverTrigger
                title="Notifications"
                aria-label={unread > 0 ? `Notifications: ${unread} new` : 'Notifications'}
                className="tap relative justify-center rounded-lg p-2 text-fg-muted hover:text-fg aria-expanded:text-fg"
            >
                <Icon name="bell" />
                {unread > 0 && <Unread count={unread} className="bottom-1/2 left-1/2 mb-0.5 ml-0.5" />}
            </PopoverTrigger>
            <PopoverContent align="end" aria-label="Notifications" className="w-96 p-0">
                <div className="flex items-center justify-between gap-3 border-b border-line px-4 py-3">
                    <h2 className="text-base font-medium">Notifications</h2>
                    <Link
                        href="/notifications?tab=channels"
                        className="text-xs text-accent-ink hover:underline"
                        onClick={() => toggle(false)}
                    >
                        Channels
                    </Link>
                </div>
                {latest.length === 0 ? (
                    <p className="px-4 py-6 text-center text-fg-muted">
                        {known ? 'Nothing has gone wrong yet.' : 'Loading…'}
                    </p>
                ) : (
                    <ul className="divide-y divide-line">
                        {latest.map((notification) => (
                            <li key={notification.uuid}>
                                <Entry notification={notification} onFollow={() => toggle(false)} />
                            </li>
                        ))}
                    </ul>
                )}
                <Link
                    href="/notifications"
                    onClick={() => toggle(false)}
                    className="block border-t border-line px-4 py-3 text-center font-medium hover:bg-hover"
                >
                    {unlisted > 0 ? `Show all, ${unlisted} more new` : 'Show all'}
                </Link>
            </PopoverContent>
        </Popover>
    );
}

function Unread({ count, className }: { count: number; className: string }) {
    return (
        <span
            aria-hidden
            className={cn(
                'absolute flex h-4 min-w-4 items-center justify-center rounded-full bg-inverse px-1 text-xs leading-none font-medium text-inverse-fg tabular-nums ring-2 ring-bg',
                className,
            )}
        >
            {count > 9 ? '9+' : count}
        </span>
    );
}

/** Where the top bar has no room for the bell: the count on the button whose menu leads there. */
export function NotificationMark() {
    const unread = useRecent(useUnlocked())?.unread ?? 0;

    return (
        unread > 0 && (
            <>
                <Unread count={unread} className="top-0 right-0" />
                <span className="sr-only">, notifications: {unread} new</span>
            </>
        )
    );
}

/** The bell as an entry of that menu. */
export function NotificationMenuItem() {
    const unlocked = useUnlocked();
    const unread = useRecent(unlocked)?.unread ?? 0;

    return (
        unlocked && (
            <DropdownMenuItem render={<Link href="/notifications" />}>
                <Icon name="bell" className="text-fg-subtle group-data-highlighted:text-fg" />
                Notifications
                {unread > 0 && <span className="ml-auto text-fg-muted tabular-nums">{unread} new</span>}
            </DropdownMenuItem>
        )
    );
}

function Entry({ notification, onFollow }: { notification: HubNotification; onFollow: () => void }) {
    const { status, title, body, path, created_at, unread } = notification;

    return (
        <Link href={path ?? '/notifications'} onClick={onFollow} className="block px-4 py-3 hover:bg-hover">
            <span className="flex items-center justify-between gap-3 text-xs text-fg-muted">
                <Status value={status} />
                <Time value={created_at} className="shrink-0" />
            </span>
            <span className={unread ? 'mt-1 block font-semibold wrap-anywhere' : 'mt-1 block wrap-anywhere'}>
                {title}
                {unread && <span className="sr-only"> (new)</span>}
            </span>
            {body && <span className="mt-0.5 line-clamp-2 text-xs wrap-anywhere text-fg-muted">{body}</span>}
        </Link>
    );
}
