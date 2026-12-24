import { useEffect, useRef, useState } from 'react';

import LogView from '@/components/ui/LogView';
import Skeleton from '@/components/ui/Skeleton';
import { isActive } from '@/lib/history';
import { getJson } from '@/lib/http';
import { POLL_HEADER } from '@/lib/unlock';

interface Answer {
    status: string;
    log: string;
    finished_at: string | null;
}

const EVERY = 1500;

/**
 * The log of a deployment or a backup, fetched when its row is opened: a list never carries logs.
 * While the operation runs, it is asked for again and the end stays in view.
 */
export default function OperationLog({ url, label, status }: { url: string; label: string; status: string }) {
    const [answer, setAnswer] = useState<Answer | null>(null);
    const [failed, setFailed] = useState(false);
    const [attempt, setAttempt] = useState(0);
    // Followed from the start of a running operation, and still after it ends: its last lines matter most.
    const follow = useRef(isActive(status));
    follow.current ||= isActive(status);
    const running = isActive(answer?.status ?? status);

    // `status` is in here so that a row the list says is done gets its final log.
    useEffect(() => {
        let gone = false;
        let timer: ReturnType<typeof setTimeout> | undefined;

        const ask = async (unattended: boolean) => {
            let next = isActive(status);
            try {
                const fresh = await getJson<Answer>(url, unattended ? { [POLL_HEADER]: '1' } : {});
                if (gone) return;
                setAnswer(fresh);
                setFailed(false);
                next = isActive(fresh.status);
            } catch {
                if (gone) return;
                setFailed(true);
            }
            if (next) timer = setTimeout(() => void ask(true), EVERY);
        };
        void ask(false);

        return () => {
            gone = true;
            clearTimeout(timer);
        };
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
