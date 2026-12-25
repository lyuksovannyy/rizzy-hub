import { isActive } from '@/lib/history';

const EVERY = 1500;

/**
 * Asks for an operation's log until an answer says it has ended. A failed request is tried again
 * for as long as the last answer (or `status`, before there is one) says it runs: that answer may
 * be the one with the last lines. Returns what stops it.
 */
export function followLog<T extends { status: string }>({
    status,
    ask,
    unattended,
    onAnswer,
    onFailure,
}: {
    status: string;
    /** `unattended` when nobody asked for this request, so it must not count as using the hub. */
    ask: (unattended: boolean) => Promise<T>;
    unattended: boolean;
    onAnswer: (answer: T) => void;
    onFailure: () => void;
}): () => void {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let last = status;

    const next = async (unattended: boolean) => {
        try {
            const answer = await ask(unattended);
            if (stopped) return;
            last = answer.status;
            onAnswer(answer);
        } catch {
            if (stopped) return;
            onFailure();
        }
        if (isActive(last)) timer = setTimeout(() => void next(true), EVERY);
    };
    void next(unattended);

    return () => {
        stopped = true;
        clearTimeout(timer);
    };
}
