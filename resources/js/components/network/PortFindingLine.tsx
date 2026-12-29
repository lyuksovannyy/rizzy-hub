import Icon from '@/components/ui/Icon';
import { cn } from '@/lib/utils';
import type { PortFinding } from '@/types/ports';

export const findingTone = { error: 'text-danger', warning: 'text-warning' } as const;

const WARNING = 'Warning: ';

/** A finding in a region that is read out, where nobody sees its colour or its icon. */
export const spoken = ({ severity, message }: PortFinding) => (severity === 'warning' ? WARNING + message : message);

/** How serious a finding is without its colour: an icon, and a word for screen readers. */
export function FindingSign({ severity }: Pick<PortFinding, 'severity'>) {
    return (
        <>
            <Icon
                name={severity === 'error' ? 'failed' : 'caution'}
                size={14}
                className={cn('shrink-0', severity === 'warning' && 'text-warning-icon')}
            />
            {severity === 'warning' && <span className="sr-only">{WARNING}</span>}
        </>
    );
}

/** What the hub has against a typed port, and what the form itself can add to that. */
export function FindingText({ finding, more }: { finding: PortFinding; more?: string | null }) {
    return (
        <span className={cn('flex gap-1.5', findingTone[finding.severity])}>
            <span className="flex h-[1lh] shrink-0 items-center">
                <FindingSign severity={finding.severity} />
            </span>
            <span className="min-w-0">
                {finding.message}
                {more && ` ${more}`}
            </span>
        </span>
    );
}

/** The same in the one line under the port's field. */
export default function PortFindingLine({
    id,
    finding,
    more,
}: {
    id: string;
    finding: PortFinding;
    more?: string | null;
}) {
    return (
        <p id={id} className="mt-1.5 text-xs">
            <FindingText finding={finding} more={more} />
        </p>
    );
}
