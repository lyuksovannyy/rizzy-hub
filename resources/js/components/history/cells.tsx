import type { ReactNode } from 'react';

import Time from '@/components/ui/Time';
import Status, { statusLabel } from '@/components/ui/Status';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import { dayLabel, duration, humanSize, optionsOf, secondsBetween, shortCause, triggerLabels } from '@/lib/history';

/** What every history row has. */
interface Operation {
    status: string;
    reason: string | null;
    created_at: string;
    finished_at: string | null;
    day: string;
}

/** A job's status, with the cause of a failure on a quieter line. The expanded row has all of it. */
export function JobStatus({ status, detail, reason }: { status: string; detail?: string; reason: string | null }) {
    return (
        <span className="block min-w-0">
            <Status value={status} kind="job" detail={detail} />
            {reason && (
                <span className="line-clamp-2 max-w-md text-xs text-fg-muted" title={reason}>
                    {shortCause(reason)}
                </span>
            )}
        </span>
    );
}

/** The name of a history row: when exactly, and on a quieter line how long ago and what else tells it apart. */
export function Moment({
    at,
    before,
    after,
    children,
}: {
    at: string;
    before?: string;
    after?: ReactNode;
    children?: ReactNode;
}) {
    return (
        <span className="block">
            <span className="flex items-center gap-x-2 whitespace-nowrap">
                <span>
                    {before}
                    <Time value={at} form="full" />
                </span>
                {after}
            </span>
            <span className="block text-xs font-normal text-fg-muted">
                <Time value={at} />
                {children}
            </span>
        </span>
    );
}

export const statusOptions = (values: string[]) =>
    optionsOf(Object.fromEntries(values.map((value) => [value, statusLabel(value, 'job')])));

/** When it started and how long it took. */
export function timing<T extends Operation>(label: string): Column<T>[] {
    return [
        {
            id: 'created',
            label,
            value: (row) => row.created_at,
            filter: { kind: 'date' },
            sortable: true,
            mobile: 'secondary',
            nowrap: true,
        },
        {
            id: 'duration',
            label: 'Duration',
            value: (row) => secondsBetween(row.created_at, row.finished_at),
            cell: (row) => {
                const seconds = secondsBetween(row.created_at, row.finished_at);
                return seconds === null ? (
                    <span className="text-fg-subtle">–</span>
                ) : (
                    <span className="tabular-nums">{duration(seconds)}</span>
                );
            },
            align: 'end',
            nowrap: true,
        },
    ];
}

/**
 * The columns every backup list has. `copies` says which destinations hold the backup and how many
 * were meant to; `down`, how many containers did not start again. `others` are results only this
 * kind of backup can have, and `triggers` the ways it can come about.
 */
export function backupColumns<T extends Operation & { trigger: string; size_bytes: number }>(
    destinations: string[],
    copies: (row: T) => { held: string[]; of: number; down?: number },
    others: string[] = [],
    triggers: string[] = ['schedule', 'manual'],
): Column<T>[] {
    const [created, took] = timing<T>('Made');

    return [
        { ...created, cell: (row) => <Moment at={row.created_at} />, visibility: 'required', mobile: 'primary' },
        {
            id: 'status',
            label: 'Result',
            value: (row) => row.status,
            cell: (row) => {
                const { held, of, down = 0 } = copies(row);
                const what = held.length < of ? `${held.length} of ${of} copies` : `${down} not started again`;
                const detail = row.status === 'partial' ? what : undefined;
                return <JobStatus status={row.status} detail={detail} reason={row.reason} />;
            },
            filter: {
                kind: 'multi',
                options: statusOptions(['running', 'queued', 'failed', ...others, 'partial', 'succeeded']),
            },
            searchable: (row) => row.reason ?? '',
            searchLabel: 'reason',
            mobile: 'secondary',
        },
        {
            id: 'destinations',
            label: 'Stored on',
            value: (row) => copies(row).held,
            cell: (row) => {
                const { held } = copies(row);
                return held.length === 0 ? <span className="text-fg-subtle">–</span> : held.join(', ');
            },
            filter: { kind: 'multi', options: destinations.map((name) => ({ value: name, label: name })) },
            searchable: true,
            searchLabel: 'destination',
        },
        {
            id: 'size',
            label: 'Size',
            value: (row) => row.size_bytes,
            cell: (row) =>
                row.size_bytes > 0 ? (
                    <span className="tabular-nums">{humanSize(row.size_bytes)}</span>
                ) : (
                    // A phone's row has no heading to say what the dash is about.
                    <span className="text-fg-subtle max-md:hidden">–</span>
                ),
            sortable: true,
            align: 'end',
            nowrap: true,
            mobile: 'secondary',
        },
        {
            id: 'trigger',
            label: 'Started by',
            value: (row) => row.trigger,
            filter: { kind: 'multi', options: optionsOf(triggerLabels, triggers) },
            nowrap: true,
        },
        { ...took, visibility: 'optIn' },
    ];
}

/** Whether there is anything in the backup to restore. */
export const isRestorable = (status: string) => status === 'succeeded' || status === 'partial';

export const byDay = <T extends Operation>(): ListGrouping<T> => ({
    id: 'day',
    label: 'Day',
    key: (row) => row.day,
    format: dayLabel,
});
