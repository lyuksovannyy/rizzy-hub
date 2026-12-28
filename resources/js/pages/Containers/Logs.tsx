import { router } from '@inertiajs/react';
import { useDeferredValue, useMemo, useState } from 'react';

import ContainerName from '@/components/containers/ContainerName';
import OwnerName from '@/components/containers/OwnerName';
import { machineName } from '@/components/containers/fleet';
import { useLogStream } from '@/components/containers/useLogStream';
import type { LogState } from '@/components/containers/useLogStream';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Icon from '@/components/ui/Icon';
import LogView from '@/components/ui/LogView';
import Menu, { MenuChoice } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import SearchField from '@/components/ui/SearchField';
import { StatusIcon } from '@/components/ui/Status';
import type { State } from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import { shownName } from '@/lib/containers';
import { searchLines, showLine } from '@/lib/logs';
import { requestUnlock } from '@/lib/unlock';
import type { Machine, Owner } from '@/types/containers';
import type { Display } from '@/types/look';

interface Props {
    machine: Machine;
    name: string;
    /** Missing until its machine answered, for a container the hub did not deploy. */
    display?: Display | null;
    /** The service or database it is part of, when the hub started it. */
    owner: Owner | null;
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

const states: Record<LogState, State> = {
    connecting: { label: 'Connecting…', tone: 'info', icon: 'progress', live: true },
    following: { label: 'Following', tone: 'success', icon: 'done' },
    ended: { label: 'The container stopped, so its log ended', tone: 'neutral', icon: 'stop' },
    failed: { label: 'The log could not be read; its last line says why', tone: 'danger', icon: 'failed' },
    locked: { label: 'The hub locked, so the log stopped', tone: 'neutral', icon: 'lock' },
    lost: { label: 'The connection to the hub was lost', tone: 'warning', icon: 'unreachable' },
};

const counted = (lines: number) => `${lines} ${lines === 1 ? 'line' : 'lines'}`;

export default function ContainerLogs({ machine, name, display, owner, tail, since }: Props) {
    const known = shownName(name, display);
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
    const span = since === null ? '' : String(since);
    const options = spans.some((known) => known.value === span)
        ? spans
        : [...spans, { value: span, label: `Last ${span} seconds` }];
    const written = options.find((option) => option.value === span)!.label;
    const reopen = (next: string) =>
        router.get(`${path}/logs`, next ? { since: next } : {}, {
            only: ['since'],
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
        <AppLayout title={`${known} logs`} crumbs={[{ label: known }, { label: 'Logs' }]}>
            <PageHeader
                icon="containers"
                title="Logs"
                description={
                    <span className="wrap-anywhere">
                        <ContainerName name={name} display={display} lines="one" />
                        {known !== name && <span className="font-mono text-xs"> {name}</span>} on {machineName(machine)}
                        {owner && (
                            <>
                                , part of <OwnerName owner={owner} />
                            </>
                        )}
                    </span>
                }
                actions={
                    <Button variant="ghost" icon="code" href={`${path}/terminal`}>
                        Shell
                    </Button>
                }
            />
            <div role="group" aria-label="Find in the log" className="flex flex-wrap items-center gap-2">
                <SearchField
                    label="Search the log"
                    placeholder="Search the log…"
                    className="min-w-0 max-sm:basis-full sm:max-w-sm sm:flex-1 sm:basis-56"
                    value={search}
                    onChange={setSearch}
                />
                <Menu
                    label={`Written in: ${written}`}
                    align="start"
                    trigger={
                        <>
                            <Icon name="clock" />
                            {written}
                        </>
                    }
                >
                    {() => <MenuChoice label="Written in" value={span} options={options} onChange={reopen} />}
                </Menu>
                <label className="flex min-h-9 items-center gap-2 text-sm max-sm:ml-auto sm:ml-2 pointer-coarse:min-h-11">
                    <Checkbox checked={times} onCheckedChange={(checked) => setTimes(checked)} />
                    Show times
                </label>
            </div>

            <div className="space-y-2">
                <div className="flex min-h-7 flex-wrap items-center gap-x-3 gap-y-1">
                    <span role="status" className="inline-flex items-center gap-1.5 text-sm">
                        <StatusIcon state={states[state]} />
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
