/** Words and numbers the history lists share. */

import { timeIn } from '@/lib/time';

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

/** A failed deploy's reason ends with what became of the version before it. */
const OUTCOME = /\s*(The version before it .*)$/;

/** Why it failed, and what runs now when the hub said so. */
export function causeAndOutcome(reason: string): { cause: string; outcome: string | null } {
    const outcome = OUTCOME.exec(reason)?.[1] ?? null;
    const cause = outcome ? reason.replace(OUTCOME, '') : reason;

    return cause ? { cause, outcome } : { cause: reason, outcome: null };
}

/** What an engine puts around every error, and the names it gives to containers. */
const plainly = (text: string) =>
    text
        .replace(/`[\w.-]+` failed: /g, '')
        .replace(/\b(Error( response from daemon)?|level=\w+|exit status \d+): /gi, '')
        .replace(/ ?"?\b[0-9a-f]{12,64}\b"?/g, '');

/**
 * A reason for a list. It starts with what fell and ends with why, each part after a colon, so one that is
 * too long loses its middle. The open row has all of it.
 */
export function shortCause(reason: string, longest = 120): string {
    const cause = plainly(causeAndOutcome(reason).cause);
    if (cause.length <= longest) return cause;

    const [first, ...others] = cause.split(': ');
    let end = '';
    for (const part of others.slice(1).reverse()) {
        const more = end ? `${part}: ${end}` : part;
        if (first.length + more.length + 3 > longest) break;
        end = more;
    }
    if (end) return `${first} … ${end}`;

    const start = cause.slice(0, longest);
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

/** A `2026-12-24` day as a group's name: "Thu, 24 Dec 2026". */
export const dayLabel = (day: string) => timeIn(day, 'day');
