import { router } from '@inertiajs/react';
import { useDeferredValue, useMemo, useState } from 'react';

import { useLogStream } from '@/components/containers/useLogStream';
import type { LogState } from '@/components/containers/useLogStream';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import LogView from '@/components/ui/LogView';
import PageHeader from '@/components/ui/PageHeader';
import SelectField from '@/components/ui/SelectField';
import AppLayout from '@/layouts/AppLayout';
import { searchLines, showLine } from '@/lib/logs';
import { requestUnlock } from '@/lib/unlock';
import { cn } from '@/lib/utils';
import type { Machine } from '@/types/containers';

interface Props {
    machine: Machine;
    name: string;
    /** How many of the older lines it starts with. */
    tail: number;
    since: number | null;
}

const spans = [
    { value: '', label: 'Any time' },
    { value: '600', label: 'Last 10 minutes' },
    { value: '3600', label: 'Last hour' },
    { value: '86400', label: 'Last day' },
    { value: '604800', label: 'Last week' },
];

const states: Record<LogState, { label: string; dot: string }> = {
    connecting: { label: 'Connecting…', dot: 'bg-info motion-safe:animate-pulse' },
    following: { label: 'Following', dot: 'bg-success' },
    ended: { label: 'The container stopped, so its log ended', dot: 'bg-fg-subtle' },
    failed: { label: 'The log could not be read; its last line says why', dot: 'bg-danger' },
    locked: { label: 'The hub locked, so the log stopped', dot: 'bg-fg-subtle' },
    lost: { label: 'The connection to the hub was lost', dot: 'bg-warning' },
};

const counted = (lines: number) => `${lines} ${lines === 1 ? 'line' : 'lines'}`;

export default function ContainerLogs({ machine, name, tail, since }: Props) {
    const path = `/containers/${machine.id}/${encodeURIComponent(name)}`;
    const query = since === null ? '' : `?since=${since}`;
    const { lines, dropped, state, again } = useLogStream(`${path}/logs/stream${query}`);
    const [search, setSearch] = useState('');
    const [times, setTimes] = useState(true);
    const wanted = useDeferredValue(search);

    const shown = useMemo(
        () =>
            searchLines(
                lines.map((line) => showLine(line, times)),
                wanted,
            ),
        [lines, times, wanted],
    );
    const text = useMemo(() => shown.join('\n'), [shown]);
    const reopen = (span: string) =>
        router.get(`${path}/logs`, span ? { since: span } : {}, {
            preserveState: true,
            preserveScroll: true,
            replace: true,
        });
    const over = !['connecting', 'following'].includes(state);
    const label = [
        wanted.trim() ? `${shown.length} of ${counted(lines.length)} match` : counted(lines.length),
        dropped > 0 && `${dropped} older ones dropped`,
    ]
        .filter(Boolean)
        .join(', ');

    return (
        <AppLayout title={`${name} logs`} crumbs={[{ label: name }, { label: 'Logs' }]}>
            <PageHeader
                icon="containers"
                title="Logs"
                description={
                    <span className="wrap-anywhere">
                        <span className="font-mono">{name}</span> on {machine.name}
                    </span>
                }
                actions={
                    <Button variant="ghost" icon="code" href={`${path}/terminal`}>
                        Shell
                    </Button>
                }
            />
            <div className="grid grid-cols-2 items-end gap-3 lg:grid-cols-[minmax(0,1fr)_13rem_auto]">
                <div className="col-span-2 lg:col-span-1">
                    <label htmlFor="log-search" className="label">
                        Search
                    </label>
                    <input
                        id="log-search"
                        type="search"
                        className="input"
                        placeholder="error timeout"
                        value={search}
                        onChange={(event) => setSearch(event.target.value)}
                    />
                </div>
                <SelectField
                    label="Written in"
                    value={since === null ? '' : String(since)}
                    onChange={(event) => reopen(event.target.value)}
                    options={
                        since === null || spans.some((span) => span.value === String(since))
                            ? spans
                            : [...spans, { value: String(since), label: `Last ${since} seconds` }]
                    }
                />
                <label className="flex min-h-9 items-center gap-2 text-sm">
                    <Checkbox checked={times} onCheckedChange={(checked) => setTimes(checked)} />
                    Show times
                </label>
            </div>

            <div className="space-y-2">
                <div className="flex min-h-7 flex-wrap items-center gap-x-3 gap-y-1">
                    <span role="status" className="inline-flex items-center gap-2 text-sm">
                        <span aria-hidden className={cn('size-2 shrink-0 rounded-full', states[state].dot)} />
                        {states[state].label}
                    </span>
                    {over && (
                        <Button
                            type="button"
                            variant="ghost"
                            size="sm"
                            onClick={() => (state === 'locked' ? requestUnlock(undefined, null, again) : again())}
                        >
                            {state === 'locked' ? 'Unlock and follow again' : 'Follow again'}
                        </Button>
                    )}
                    <span className="text-xs text-fg-muted sm:ml-auto">Starts with the last {tail} lines at most</span>
                </div>
                <LogView
                    follow
                    text={text}
                    label={label}
                    empty={
                        state === 'connecting'
                            ? 'Connecting…'
                            : wanted.trim()
                              ? 'No line matches.'
                              : `Nothing printed ${since === null ? 'yet' : 'in that time'}. New lines show up here.`
                    }
                    className="max-h-[65vh] min-h-48"
                />
            </div>
        </AppLayout>
    );
}
