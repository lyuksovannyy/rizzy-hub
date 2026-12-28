import { StatusIcon, stateOf } from '@/components/ui/Status';
import { summarise } from '@/lib/workload';
import type { StatusCount } from '@/lib/workload';

/** One of them, for a place that lays them out itself. */
export const CountOf = ({ status, label, count }: StatusCount) => (
    <span className="flex items-center gap-1.5 whitespace-nowrap">
        <StatusIcon state={stateOf(status)} />
        <span>
            <span className="tabular-nums">{count}</span> {label}
        </span>
    </span>
);

/** How a group of services is doing, in one line: "3 healthy, 1 down". Nothing without services. */
export default function StatusCounts({ services }: { services: { status: string }[] }) {
    const counts = summarise(services);
    if (counts.length === 0) return null;

    return (
        <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
            {counts.map((count) => (
                <CountOf key={count.status} {...count} />
            ))}
        </span>
    );
}
