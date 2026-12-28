import type { ReactNode } from 'react';

import Icon from '@/components/ui/Icon';
import { cn } from '@/lib/utils';
import type { Comparison } from '@/types/backups';

/** What differs between a backup and its service. Nothing when they fit. */
export default function ComparisonNotice({ comparison, children }: { comparison: Comparison; children?: ReactNode }) {
    if (comparison.level === 'none') return null;
    const major = comparison.level === 'major';

    return (
        <div
            className={cn(
                'flex items-start gap-2.5 rounded-lg border px-3.5 py-3 text-sm',
                major ? 'border-danger/40 bg-danger/10' : 'border-warning/40 bg-warning/10',
            )}
        >
            <Icon name="caution" className={cn('mt-0.5 shrink-0', major ? 'text-danger' : 'text-warning')} />
            <div className="min-w-0 space-y-2">
                {children && <p className="font-medium">{children}</p>}
                <ul className="max-h-80 space-y-1.5 overflow-y-auto">
                    {comparison.differences.map(({ level, text }) => (
                        <li key={text} className="wrap-anywhere">
                            {major && level === 'major' && <span className="sr-only">Major: </span>}
                            <Quoted text={text} />
                        </li>
                    ))}
                </ul>
            </div>
        </div>
    );
}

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
