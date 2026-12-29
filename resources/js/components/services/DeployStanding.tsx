import type { MouseEvent } from 'react';

import Status from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { causeAndOutcome, operationLabel, shortCause } from '@/lib/history';
import type { LatestDeployment } from '@/types/history';
import type { PortFinding } from '@/types/ports';

/** Why an operation failed, short enough for a line, and what became of the service. */
export function FailureReason({ reason }: { reason: string }) {
    const { cause, outcome } = causeAndOutcome(reason);

    return (
        <>
            {cause && <span title={cause}>{shortCause(cause).replace(/([^.!?…])$/, '$1.')}</span>} {outcome}
        </>
    );
}

/**
 * Whether what is said under the Compose text, whose `ports` these are, is why it failed. A draft that dealt
 * with it, or that can't be read, says nothing there.
 */
export const isAboutPorts = (latest: LatestDeployment | null, ports: PortFinding[]) =>
    ports.some(({ severity, message }) => severity === 'error' && latest?.reason?.includes(message));

/**
 * One line under the tabs, on each of them, while what runs isn't what was asked for: the last deploy
 * failed, or what is saved was never deployed. The status above says only how the containers are.
 */
export default function DeployStanding({
    latest,
    undeployed,
    explained,
    onDeployments,
}: {
    latest: LatestDeployment | null;
    undeployed: boolean;
    /** Where the open tab says itself why it failed: what stands here instead. */
    explained?: string;
    onDeployments: () => void;
}) {
    if (latest?.status === 'failed') {
        const open = (event: MouseEvent) => {
            if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
            event.preventDefault();
            onDeployments();
        };

        return (
            <div role="status" className="flex flex-wrap items-baseline gap-x-3 gap-y-1 text-sm">
                <span>
                    Last {operationLabel(latest).toLowerCase()} <Status value="failed" kind="job" />{' '}
                    <Time value={latest.created_at} className="text-fg-muted" />
                </span>
                {explained !== '' && (
                    <span className="min-w-0 wrap-anywhere text-fg-muted">
                        {explained ?? <FailureReason reason={latest.reason ?? ''} />}
                    </span>
                )}
                <a href="?tab=deployments" onClick={open} className="tap text-accent-ink hover:underline">
                    See its log
                </a>
            </div>
        );
    }
    if (!undeployed) return null;

    return (
        <p role="status" className="flex flex-wrap items-baseline gap-x-3 gap-y-1 text-sm">
            <span>
                Saved changes <Status value="new" />
            </span>
            <span className="text-fg-muted">The version before them runs until the next deploy.</span>
        </p>
    );
}
