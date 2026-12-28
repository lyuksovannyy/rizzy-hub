import type { MouseEvent } from 'react';

import { JobStatus } from '@/components/history/cells';
import { FailureReason } from '@/components/services/DeployStanding';
import Icon from '@/components/ui/Icon';
import Time from '@/components/ui/Time';
import { duration, isActive, operationLabel, secondsBetween, triggerLabels, versionOf } from '@/lib/history';
import type { LatestDeployment } from '@/types/history';

/** How the last operation went. The card itself is the way to the Deployments tab, which has the log. */
export default function LastDeployment({ latest, onOpen }: { latest: LatestDeployment; onOpen: () => void }) {
    const took = secondsBetween(latest.created_at, latest.finished_at);
    const version = versionOf(latest);
    const startedBy = latest.trigger && latest.trigger !== 'rollback' ? triggerLabels[latest.trigger] : null;

    const open = (event: MouseEvent) => {
        // With a key or another button the browser opens the tab's own address, as for any link.
        if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
        event.preventDefault();
        onOpen();
    };

    return (
        <a
            href="?tab=deployments"
            onClick={open}
            className="card card-interactive flex items-center gap-3 text-sm focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-focus"
        >
            <div className="min-w-0 flex-1 space-y-1.5">
                <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
                    <h2 className="text-base font-medium">Last deployment</h2>
                    <span className="text-xs text-fg-muted">
                        <Time value={latest.created_at} />
                        {took !== null && <span className="tabular-nums">, took {duration(took)}</span>}
                    </span>
                </div>
                <div className="flex flex-wrap items-start gap-x-3 gap-y-1">
                    <JobStatus
                        status={latest.cancelling && isActive(latest.status) ? 'cancelling' : latest.status}
                        reason={null}
                    />
                    <span className="min-w-0 text-fg-muted">
                        {operationLabel(latest)}
                        {version && (
                            <>
                                {' · '}
                                <span className="font-mono text-xs wrap-anywhere">{version}</span>
                            </>
                        )}
                        {startedBy && ` · ${startedBy}`}
                    </span>
                </div>
                {latest.reason && (
                    <p className="line-clamp-3 max-w-prose wrap-anywhere text-fg-muted">
                        {latest.status === 'failed' ? <FailureReason reason={latest.reason} /> : latest.reason}
                    </p>
                )}
            </div>
            <Icon name="chevronRight" className="shrink-0 text-fg-subtle" />
        </a>
    );
}
