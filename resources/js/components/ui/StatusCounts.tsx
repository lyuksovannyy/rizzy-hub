import { StatusIcon, stateOf } from '@/components/ui/Status';
import { summarise } from '@/lib/workload';

/** How a group of services is doing, in one line: "3 healthy, 1 down". Nothing without services. */
export default function StatusCounts({ services }: { services: { status: string }[] }) {
    const counts = summarise(services);
    if (counts.length === 0) return null;

    return (
        <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
            {counts.map(({ status, label, count }) => (
                <span key={status} className="inline-flex items-center gap-1.5 whitespace-nowrap">
                    <StatusIcon state={stateOf(status)} />
                    <span>
                        <span className="tabular-nums">{count}</span> {label}
                    </span>
                </span>
            ))}
        </span>
    );
}
