import Icon from '@/components/ui/Icon';
import { cn } from '@/lib/utils';
import type { PortFinding } from '@/types/ports';

export const findingTone = { error: 'text-danger', warning: 'text-warning' } as const;

/** How serious a finding is without its colour: an icon, and a word for screen readers. */
export function FindingSign({ severity }: Pick<PortFinding, 'severity'>) {
    return (
        <>
            <Icon name={severity === 'error' ? 'failed' : 'caution'} size={14} className="shrink-0" />
            {severity === 'warning' && <span className="sr-only">Warning: </span>}
        </>
    );
}

/** What the hub has against a typed port, in the one line under its field. */
export default function PortFindingLine({ id, finding }: { id: string; finding: PortFinding }) {
    return (
        <p id={id} className={cn('mt-1.5 flex gap-1.5 text-xs', findingTone[finding.severity])}>
            <span className="flex h-[1lh] shrink-0 items-center">
                <FindingSign severity={finding.severity} />
            </span>
            <span className="min-w-0">{finding.message}</span>
        </p>
    );
}
