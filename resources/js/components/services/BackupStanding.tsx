import type { ReactNode } from 'react';

import Breakable from '@/components/ui/Breakable';
import Status from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { meaning } from '@/lib/backups';
import type { BackupReport } from '@/types/backups';

/** How well a service is backed up: the verdict, what is behind it, and what to know besides. */
export default function BackupStanding({ report }: { report: BackupReport }) {
    const why = meaning(report);

    return (
        <section aria-label="How well it is backed up" className="card space-y-3 text-sm">
            <div className="space-y-1">
                <p className="font-medium">
                    <Status value={report.standing} detail={report.detail ?? undefined} />
                </p>
                {why && <p className="max-w-prose wrap-anywhere whitespace-pre-line text-fg-muted">{why}</p>}
            </div>
            <dl className="flex flex-wrap gap-x-10 gap-y-3 border-t border-line pt-3">
                <Fact label="Last good backup">
                    {report.last_good_at ? <Time value={report.last_good_at} form="full" /> : 'None yet'}
                </Fact>
                <Fact label="Next backup">
                    {report.next_at ? (
                        <>
                            From <Time value={report.next_at} form="full" />
                        </>
                    ) : (
                        'None planned'
                    )}
                </Fact>
            </dl>
            {report.notes.length > 0 && (
                <ul className="space-y-1 border-t border-line pt-3 text-xs text-fg-muted">
                    {report.notes.map((note) => (
                        <li key={note} className="max-w-prose">
                            <Breakable>{note}</Breakable>
                        </li>
                    ))}
                </ul>
            )}
        </section>
    );
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
    return (
        <div className="space-y-0.5">
            <dt className="text-xs text-fg-muted">{label}</dt>
            <dd>{children}</dd>
        </div>
    );
}

/** The verdict in a list, with its reason on a quieter line. `named` says what it is about where no heading does. */
export function StandingCell({ report, named = false }: { report: BackupReport; named?: boolean }) {
    return (
        <span className="block min-w-0">
            {named && <span className="in-[table]:hidden">Backups: </span>}
            <Status value={report.standing} detail={report.detail ?? undefined} />
            {report.reason && (
                <span className="line-clamp-2 max-w-md min-w-[26ch] text-xs text-fg-muted" title={report.reason}>
                    {report.reason}
                </span>
            )}
        </span>
    );
}
