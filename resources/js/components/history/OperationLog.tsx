import { useEffect, useRef, useState } from 'react';

import LogView from '@/components/ui/LogView';
import Skeleton from '@/components/ui/Skeleton';
import { followLog } from '@/lib/followLog';
import { isActive } from '@/lib/history';
import { getJson } from '@/lib/http';
import { POLL_HEADER } from '@/lib/unlock';

interface Answer {
    status: string;
    log: string;
    finished_at: string | null;
}

/**
 * The log of a deployment or a backup, fetched when its row is opened: a list never carries logs.
 * While the operation runs, it is asked for again and the end stays in view.
 */
export default function OperationLog({
    url,
    label,
    status,
    openedItself = false,
}: {
    url: string;
    label: string;
    status: string;
    /** Nobody opened the row, so loading its log doesn't count as using the hub. */
    openedItself?: boolean;
}) {
    const [answer, setAnswer] = useState<Answer | null>(null);
    const [failed, setFailed] = useState(false);
    const [attempt, setAttempt] = useState(0);
    // Followed from the start of a running operation, and still after it ends: its last lines matter most.
    const follow = useRef(isActive(status));
    follow.current ||= isActive(status);
    const running = isActive(answer?.status ?? status);

    // The attempt whose request counted as someone using the hub. A run for a changed `status`,
    // so that a row the list says is done gets its final log, doesn't count again.
    const counted = useRef(openedItself ? 0 : null);

    const latest = useRef(answer);
    latest.current = answer;
    useEffect(() => {
        const unattended = counted.current === attempt;
        counted.current = attempt;

        return followLog<Answer>({
            // A list may say it is done while the log on screen still lacks its end...
            status: latest.current?.status ?? status,
            ask: (unattended) => getJson<Answer>(url, unattended ? { [POLL_HEADER]: '1' } : {}),
            unattended,
            onAnswer: (fresh) => {
                setAnswer(fresh);
                setFailed(false);
            },
            onFailure: () => setFailed(true),
        });
    }, [url, status, attempt]);

    if (answer) {
        return (
            <div className="space-y-2">
                <LogView
                    label={label}
                    text={answer.log}
                    follow={follow.current}
                    empty={running ? 'Waiting for the first line' : 'This one left no log'}
                />
                {failed && running && (
                    <p role="status" className="text-xs text-warning">
                        The hub stopped answering. Trying again.
                    </p>
                )}
            </div>
        );
    }

    return failed ? (
        <p role="alert" className="flex flex-wrap items-center gap-3 text-sm text-danger">
            Could not load the log. Full access may be locked, or the row was pruned.
            <button type="button" className="btn-ghost" onClick={() => setAttempt(attempt + 1)}>
                Try again
            </button>
        </p>
    ) : (
        <div role="status">
            <span className="sr-only">Loading the log</span>
            <Skeleton className="h-28" />
        </div>
    );
}
