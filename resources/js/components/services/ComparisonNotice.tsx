import type { ReactNode } from 'react';

import Icon from '@/components/ui/Icon';
import { cn } from '@/lib/utils';
import type { Comparison } from '@/types/backups';

/** What differs between a backup and its service, read out when it arrives. Nothing when they fit. */
export default function ComparisonNotice({
    id,
    comparison,
    children,
}: {
    /** For the button that goes on in spite of it. */
    id?: string;
    comparison: Comparison;
    children?: ReactNode;
}) {
    if (comparison.level === 'none') return null;
    const major = comparison.level === 'major';
    const worst = comparison.differences.filter(({ level }) => level === comparison.level);
    const others = comparison.differences.filter(({ level }) => level !== comparison.level);

    return (
        <div
            id={id}
            role="alert"
            className={cn(
                'flex items-start gap-2.5 rounded-lg border px-3.5 py-3 text-sm',
                major ? 'border-danger/40 bg-danger/10' : 'border-warning/40 bg-warning/10',
            )}
        >
            <Icon name="caution" className={cn('mt-0.5 shrink-0', major ? 'text-danger' : 'text-warning')} />
            <div className="min-w-0 space-y-2">
                {children && <p className="font-medium">{children}</p>}
                <div className="max-h-80 space-y-2 overflow-y-auto">
                    <Differences differences={worst} />
                    {others.length > 0 && (
                        <div className="space-y-1.5 text-fg-muted">
                            <p className="text-xs font-medium">Also different</p>
                            <Differences differences={others} />
                        </div>
                    )}
                </div>
            </div>
        </div>
    );
}

const Differences = ({ differences }: Pick<Comparison, 'differences'>) => (
    <ul className="space-y-1.5">
        {differences.map(({ text }) => (
            <li key={text} className="wrap-anywhere">
                <Quoted text={text} />
            </li>
        ))}
    </ul>
);

/** The hub puts a volume's name between backticks. */
function Quoted({ text }: { text: string }) {
    return text.split('`').map((part, at) =>
        at % 2 === 1 ? (
            <code key={at} className="font-mono text-xs">
                {part}
            </code>
        ) : (
            part
        ),
    );
}
