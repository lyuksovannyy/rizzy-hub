import { useMemo } from 'react';
import type { ReactNode } from 'react';

import Time from '@/components/ui/Time';
import { DISK_FULL, diskPercent, memoryPercent, stretches } from '@/lib/figures';
import { humanSize } from '@/lib/history';
import type { Figures, Look } from '@/types/health';

const HOUR = 60 * 60 * 1000;
/** Two looks missed: the line would claim something nobody saw. */
const GAP = 15 * 60 * 1000;

type Figure = 'cpu' | 'memory' | 'disk';

/** What the health watch saw on this server: the latest figures and how they went in the last day. */
export default function HealthCard({
    figures,
    looks,
    told,
}: {
    figures: Figures;
    looks: Look[] | undefined;
    /** The page already says why the server can't be reached. */
    told: boolean;
}) {
    if (!figures.sampled_at) {
        return (
            <section className="card space-y-1">
                <h2 className="text-base font-medium">Health</h2>
                <p className="text-sm text-fg-muted">
                    No figures yet. The hub looks at every server five minutes after it was set up, and every five
                    minutes from then on.
                </p>
            </section>
        );
    }
    const disk = diskPercent(figures);
    const free = figures.disk_total_bytes === null ? null : figures.disk_total_bytes - (figures.disk_used_bytes ?? 0);

    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
                <h2 className="text-base font-medium">Health</h2>
                <p className="text-xs text-fg-muted">
                    {figures.sample_error ? 'Last tried' : 'Seen'} <Time value={figures.sampled_at} />, last 24 hours
                </p>
            </div>
            {figures.sample_error && (
                <p className="text-sm wrap-anywhere text-warning">
                    The hub got no answer at its last look, so these figures are older.
                    {!told && ` ${figures.sample_error}`}
                </p>
            )}
            <dl className="grid gap-x-6 gap-y-4 sm:grid-cols-3">
                <Trend label="CPU" figure="cpu" value={figures.cpu_percent} looks={looks}>
                    of all cores
                </Trend>
                <Trend label="Memory" figure="memory" value={memoryPercent(figures)} looks={looks}>
                    {figures.memory_total_bytes !== null && `of ${humanSize(figures.memory_total_bytes)}`}
                </Trend>
                <Trend
                    label="Disk"
                    figure="disk"
                    value={disk}
                    looks={looks}
                    warning={disk !== null && disk >= DISK_FULL}
                >
                    {free !== null && `${humanSize(free)} left`}
                </Trend>
            </dl>
        </section>
    );
}

function Trend({
    label,
    figure,
    value,
    looks,
    warning = false,
    children,
}: {
    label: string;
    figure: Figure;
    value: number | null;
    looks: Look[] | undefined;
    warning?: boolean;
    children: ReactNode;
}) {
    const { paths, peak } = useMemo(() => {
        const points = (looks ?? []).map((look) => ({ at: Date.parse(look.at), value: look[figure] }));
        const end = points.at(-1)?.at ?? 0;
        const values = points.flatMap((point) => (point.value === null ? [] : [point.value]));

        return {
            paths: stretches(points, [end - 24 * HOUR, end], GAP),
            peak: values.length > 0 ? Math.max(...values) : null,
        };
    }, [looks, figure]);

    return (
        <div className="min-w-0">
            <dt className="text-xs text-fg-muted">{label}</dt>
            <dd>
                <p className="flex flex-wrap items-baseline gap-x-2">
                    <span className={`text-2xl font-semibold tabular-nums ${warning ? 'text-warning' : ''}`}>
                        {value === null ? 'Unknown' : `${value}%`}
                    </span>
                    <span className="text-xs text-fg-muted">
                        {warning && 'Almost full, '}
                        {children}
                    </span>
                </p>
                <svg
                    viewBox="0 0 100 100"
                    preserveAspectRatio="none"
                    role="img"
                    aria-label={
                        peak === null ? `No ${label} history yet` : `${label} over the last 24 hours, at most ${peak}%`
                    }
                    className="mt-2 block h-12 w-full overflow-visible border-b border-line"
                >
                    {paths.map((path) => (
                        <path
                            key={path}
                            d={path}
                            fill="none"
                            strokeWidth={1.5}
                            strokeLinecap="round"
                            strokeLinejoin="round"
                            vectorEffect="non-scaling-stroke"
                            className={warning ? 'stroke-warning' : 'stroke-fg-muted'}
                        />
                    ))}
                </svg>
                <p className="mt-1 text-xs text-fg-muted tabular-nums">
                    {peak === null ? 'No history yet' : `At most ${peak}%`}
                </p>
            </dd>
        </div>
    );
}
