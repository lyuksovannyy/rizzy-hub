/** Words and numbers the history lists share. */

const ACTIVE = ['waiting', 'queued', 'running'];

export const isActive = (status: string) => ACTIVE.includes(status);

export const actionLabels: Record<string, string> = {
    deploy: 'Deploy',
    stop: 'Stop',
    restore: 'Restore',
    remove: 'Remove',
    rollback: 'Rollback',
};

/** Which version a deployment brought: its commit, else the images it named. */
export function versionOf({ commit, images }: { commit: string | null; images: string[] }): string | null {
    if (commit) return commit.slice(0, 12);
    if (images.length === 0) return null;
    const named = images.slice(0, 2).join(', ');
    return images.length > 2 ? `${named} and ${images.length - 2} more` : named;
}

/** What a deployment was: a rollback is a deploy, but nobody looks for it as one. */
export const operationOf = ({ action, trigger }: { action: string; trigger: string | null }) =>
    trigger === 'rollback' ? 'rollback' : action;

export const operationLabel = (
    deployment: { action: string; trigger: string | null },
    labels: Record<string, string> = actionLabels,
) => labels[operationOf(deployment)] ?? deployment.action;

export const triggerLabels: Record<string, string> = {
    manual: 'By hand',
    push: 'Git push',
    hub: 'By the hub',
    rollback: 'Rollback',
    update: 'Automatic update',
    restore: 'Restore',
    schedule: 'Schedule',
    upload: 'Uploaded',
};

/** A reason for a list: its start, which says what fell, and as much of the rest as fits. The open row has all of it. */
export function shortCause(reason: string, longest = 120): string {
    if (reason.length <= longest) return reason;
    const start = reason.slice(0, longest);
    // Up to a whole word, unless that costs most of it: a long address has none.
    const space = start.lastIndexOf(' ');
    return `${(space > longest / 2 ? start.slice(0, space) : start).replace(/[\s:,;.]+$/, '')}…`;
}

/** The choices of a filter, in the order of these labels. */
export const optionsOf = (labels: Record<string, string>, values = Object.keys(labels)) =>
    values.map((value) => ({ value, label: labels[value] ?? value }));

export function humanSize(bytes: number): string {
    const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
    let value = bytes;
    let unit = 0;
    while (value >= 1024 && unit < units.length - 1) {
        value /= 1024;
        unit += 1;
    }
    return unit === 0 ? `${bytes} B` : `${value.toFixed(1)} ${units[unit]}`;
}

/** Whole seconds between two timestamps, or null while there is no end. */
export function secondsBetween(start: string, end: string | null): number | null {
    if (end === null) return null;
    const seconds = Math.round((Date.parse(end) - Date.parse(start)) / 1000);
    return Number.isNaN(seconds) ? null : Math.max(0, seconds);
}

/** "42 s", "3 min 5 s", "1 h 12 min". */
export function duration(seconds: number): string {
    if (seconds < 60) return `${seconds} s`;
    const minutes = Math.floor(seconds / 60);
    if (minutes < 60) return seconds % 60 === 0 ? `${minutes} min` : `${minutes} min ${seconds % 60} s`;
    return minutes % 60 === 0 ? `${minutes / 60} h` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

const weekday = new Intl.DateTimeFormat('en-GB', {
    weekday: 'short',
    day: 'numeric',
    month: 'short',
    year: 'numeric',
});

/** A `2026-12-24` day as a group's header: "Thu, 24 Dec 2026". */
export function dayLabel(day: string): string {
    const [year, month, date] = day.split('-').map(Number);
    const at = new Date(year, month - 1, date);
    return Number.isNaN(at.getTime()) ? day : weekday.format(at);
}
