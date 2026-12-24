import Status from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import type { Preflight } from '@/types';

const severity = ['fail', 'warn', 'ok'];

/** What the read-only check found, problems first, each with the command that fixes it. */
export default function CheckList({ preflight, checkedAt }: { preflight: Preflight; checkedAt: string | null }) {
    const checks = [...preflight.checks].sort((a, b) => severity.indexOf(a.status) - severity.indexOf(b.status));

    return (
        <div className="space-y-3">
            <p className="text-xs text-fg-muted">
                {[preflight.hostname, preflight.os_id, preflight.user && `${preflight.user} (uid ${preflight.uid})`]
                    .filter(Boolean)
                    .join(', ')}
                , checked <Time value={checkedAt} />
            </p>
            <ul className="divide-y divide-line">
                {checks.map((check) => (
                    <li
                        key={check.key}
                        className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 py-2 text-sm first:pt-0 last:pb-0 sm:grid-cols-[6rem_7rem_minmax(0,1fr)]"
                    >
                        <Status value={check.status} kind="check" />
                        <span className="font-medium">{check.key}</span>
                        <span className="col-span-2 min-w-0 space-y-1 wrap-anywhere text-fg-muted sm:col-span-1">
                            <span className="block">{check.detail}</span>
                            {check.hint && <code className="block text-xs text-fg">{check.hint}</code>}
                        </span>
                    </li>
                ))}
            </ul>
        </div>
    );
}
