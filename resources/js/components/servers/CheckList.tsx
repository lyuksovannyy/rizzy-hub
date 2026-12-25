import Status from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import type { Preflight, Server } from '@/types';

const severity = ['fail', 'warn'];

/** Something is off that the hub's own setup script turns on. */
export const needsSetup = (preflight: Preflight | null) =>
    preflight?.checks.some(
        ({ status, key }) => status !== 'ok' && ['linger', 'socket', 'restart', 'quadlet'].includes(key),
    ) ?? false;

/** What the read-only check found: the problems, each with the command that fixes it, then what passed. */
export default function CheckList({ preflight, server }: { preflight: Preflight; server: Server }) {
    // A check that got no answer leaves the report of the one before it, which has no date of its own.
    const old = server.status === 'unreachable';
    const problems = preflight.checks
        .filter(({ status }) => status !== 'ok')
        .sort((a, b) => severity.indexOf(a.status) - severity.indexOf(b.status));
    const passed = preflight.checks.filter(({ status }) => status === 'ok');

    return (
        <div className="space-y-3">
            <p className="text-xs text-fg-muted">
                {[preflight.hostname, preflight.os_id, preflight.user && `${preflight.user} (uid ${preflight.uid})`]
                    .filter(Boolean)
                    .join(', ')}
                {old ? (
                    ', from before it stopped answering'
                ) : (
                    <>
                        , checked <Time value={server.checked_at} />
                    </>
                )}
            </p>
            {problems.length > 0 && <Checks checks={problems} />}
            {passed.length > 0 && (
                <details className="text-sm">
                    <summary className="flex cursor-pointer items-center">
                        <Status
                            value="ok"
                            kind="check"
                            detail={
                                problems.length > 0
                                    ? `${passed.length} of ${preflight.checks.length} checks`
                                    : `all ${passed.length} checks`
                            }
                        />
                    </summary>
                    <div className="mt-3">
                        <Checks checks={passed} />
                    </div>
                </details>
            )}
        </div>
    );
}

function Checks({ checks }: { checks: Preflight['checks'] }) {
    return (
        <ul className="divide-y divide-line">
            {checks.map((check) => (
                <li
                    key={check.key}
                    className="grid items-baseline grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 py-2 text-sm first:pt-0 last:pb-0 sm:grid-cols-[6rem_7rem_minmax(0,1fr)]"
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
    );
}
