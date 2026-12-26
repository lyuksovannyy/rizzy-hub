const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ['year', 31_536_000],
    ['month', 2_592_000],
    ['week', 604_800],
    ['day', 86_400],
    ['hour', 3_600],
    ['minute', 60],
];

const format = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' });

/** "3 days ago", "last month", "now". */
export function timeAgo(iso: string): string {
    const seconds = (new Date(iso).getTime() - Date.now()) / 1000;
    for (const [unit, size] of units) {
        if (Math.abs(seconds) >= size) {
            return format.format(Math.round(seconds / size), unit);
        }
    }
    return format.format(0, 'second');
}

const inZone = (timeZone?: string) =>
    new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short', timeZone });

let absolute = inZone();
let zone: string | null = null;

/** Every exact time is told in the hub's time zone, the one its schedules and days are in. */
export function setHubZone(name: string | null) {
    if (name === zone) return;
    zone = name;
    try {
        absolute = inZone(name ?? undefined);
    } catch {
        // A zone this browser doesn't know: the reader's own.
        absolute = inZone();
    }
}

/** Whether a value is a timestamp as the hub sends them, which nobody should have to read. */
export const isTimestamp = (value: unknown): value is string =>
    typeof value === 'string' && /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$/.test(value);

/** "13 Dec 2026, 19:40" in the reader's locale and the hub's time zone. */
export function formatTime(iso: string): string {
    const date = new Date(iso);

    return Number.isNaN(date.getTime()) ? iso : absolute.format(date);
}
