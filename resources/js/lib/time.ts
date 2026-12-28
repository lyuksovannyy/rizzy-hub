import { useSyncExternalStore } from 'react';

/** How a time is told: "3 hours ago", "27 Dec 2026, 15:30", "27 Dec 2026", "Sun, 27 Dec 2026" or "15:30". */
export type TimeForm = 'relative' | 'full' | 'date' | 'day' | 'time';

// English with 24 hours whatever the browser speaks, because the panel's text is English.
const LOCALE = 'en-GB';

const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ['year', 31_536_000],
    ['month', 2_592_000],
    ['week', 604_800],
    ['day', 86_400],
    ['hour', 3_600],
    ['minute', 60],
];

const weekday = { weekday: 'short', day: 'numeric', month: 'short', year: 'numeric' } as const;

const relative = new Intl.RelativeTimeFormat(LOCALE, { numeric: 'auto' });

const absoluteIn = (timeZone?: string) => ({
    full: new Intl.DateTimeFormat(LOCALE, { dateStyle: 'medium', timeStyle: 'short', timeZone }),
    date: new Intl.DateTimeFormat(LOCALE, { dateStyle: 'medium', timeZone }),
    day: new Intl.DateTimeFormat(LOCALE, { ...weekday, timeZone }),
    time: new Intl.DateTimeFormat(LOCALE, { timeStyle: 'short', timeZone }),
    // Sweden writes `2026-12-24 22:08:35`, which is what a log line needs.
    stamp: new Intl.DateTimeFormat('sv-SE', { dateStyle: 'short', timeStyle: 'medium', timeZone }),
});

/** A day has no zone of its own, so it is read and told in the same one. */
const wholeDay = new Intl.DateTimeFormat(LOCALE, { ...weekday, timeZone: 'UTC' });

let absolute = absoluteIn();
let zone: string | null = null;

/** Every exact time is told in the hub's time zone, the one its schedules and days are in. */
export function setHubZone(name: string | null) {
    if (name === zone) return;
    zone = name;
    try {
        absolute = absoluteIn(name ?? undefined);
    } catch {
        // A zone this browser doesn't know: the reader's own.
        absolute = absoluteIn();
    }
}

/** Whether a value is a timestamp as the hub sends them, which nobody should have to read. */
export const isTimestamp = (value: unknown): value is string =>
    typeof value === 'string' && /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$/.test(value);

/** Whether a value is a day of the hub's, like `2026-12-24`. */
export const isDay = (value: string) => /^\d{4}-\d{2}-\d{2}$/.test(value);

/** A timestamp or a day in one of the forms; what is no date comes back as it is. */
export function timeIn(iso: string, form: TimeForm): string {
    const at = Date.parse(iso);
    if (Number.isNaN(at)) return iso;
    const day = isDay(iso);
    if (form !== 'relative') return (day ? wholeDay : absolute[form]).format(at);

    // Days are counted from the hub's today, whatever the hour.
    const now = day ? Date.parse(absolute.stamp.format(Date.now()).slice(0, 10)) : Date.now();
    const seconds = (at - now) / 1000;
    for (const [unit, size] of units) {
        if (Math.abs(seconds) >= size) {
            return relative.format(Math.round(seconds / size), unit);
        }
    }
    return relative.format(0, day ? 'day' : 'second');
}

/** What hovering a time tells: how long ago for an exact one, exactly when for the other. */
export const opposite = (form: TimeForm): TimeForm => (form === 'relative' ? 'full' : 'relative');

/** "3 days ago", "last month", "now", for text that can't hold a component. */
export const timeAgo = (iso: string) => timeIn(iso, 'relative');

/** "13 Dec 2026, 19:40", for text that can't hold a component. */
export const formatTime = (iso: string) => timeIn(iso, 'full');

/** `2026-12-24 22:08:35`, for a line of a log. Its nanoseconds are more than a Date reads. */
export const stampOf = (iso: string) => absolute.stamp.format(Date.parse(iso.replace(/(\.\d{3})\d+/, '$1')));

const MINUTE = 60_000;
const listeners = new Set<() => void>();
let ticked = Date.now();
let timer: ReturnType<typeof setInterval> | undefined;

function tick() {
    ticked = Date.now();
    listeners.forEach((tell) => tell());
}

/** Runs only while somebody looks. Back on the page after an hour, the times are right at once. */
function run() {
    clearInterval(timer);
    timer = undefined;
    if (listeners.size === 0 || document.hidden) return;
    if (Date.now() - ticked >= MINUTE) tick();
    timer = setInterval(tick, MINUTE);
}

export function listen(onTick: () => void): () => void {
    listeners.add(onTick);
    if (listeners.size === 1) {
        document.addEventListener('visibilitychange', run);
        run();
    }
    return () => {
        listeners.delete(onTick);
        if (listeners.size > 0) return;
        document.removeEventListener('visibilitychange', run);
        run();
    };
}

/** Draws the component again every minute, from one timer for the whole page. Gives the time of the last tick. */
export const useNow = () =>
    useSyncExternalStore(
        listen,
        () => ticked,
        () => 0,
    );
