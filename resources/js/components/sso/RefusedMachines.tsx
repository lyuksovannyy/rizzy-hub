import { MachineName } from '@/components/apps/parts';
import { cn } from '@/lib/utils';
import type { SetupHost } from '@/types/sso';

/** The machines Authentik can't go on: each problem once, under everything that has it. */
export default function RefusedMachines({
    hosts,
    linked,
}: {
    hosts: SetupHost[];
    /** On a page that says already that none can. Off in a form, where a link would leave what was typed. */
    linked?: boolean;
}) {
    const problems = new Map<string, SetupHost[]>();
    for (const host of hosts) {
        if (host.problem) problems.set(host.problem, [...(problems.get(host.problem) ?? []), host]);
    }
    if (problems.size === 0) return null;

    return (
        <div className="space-y-1.5 text-left">
            {!linked && <p className="text-sm font-medium">Can&apos;t go on</p>}
            <ul aria-label="Machines it can't go on" className="divide-y divide-line border-y border-line">
                {[...problems].map(([problem, machines]) => (
                    <li key={problem} className="space-y-1.5 py-2.5">
                        <ul className={cn('flex flex-wrap gap-x-4 gap-y-1 text-sm', linked && 'tap-links tap-lines')}>
                            {machines.map((machine) => (
                                <li key={machine.key} className="max-w-full min-w-0">
                                    <MachineName machine={machine} linked={linked} />
                                </li>
                            ))}
                        </ul>
                        <p className="max-w-prose text-xs wrap-anywhere text-fg-muted">{problem}</p>
                    </li>
                ))}
            </ul>
        </div>
    );
}
