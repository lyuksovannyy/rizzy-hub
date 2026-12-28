export interface ConfirmRequest {
    message: string;
    action: string;
    danger: boolean;
    /** Seconds the question is on screen before it can be agreed to. */
    wait: number;
    resolve: (confirmed: boolean) => void;
}

let show: ((request: ConfirmRequest) => void) | null = null;
let approved = false;
let asking = false;

/** Whether a question is open. What is behind it, such as the dialog that asked, must not answer to Escape. */
export const isAsking = () => asking;

/** "Remove blog? It stops answering." as the question and what it costs. */
export function splitQuestion(message: string): [string, string | null] {
    const end = message.search(/\?(\s|$)/);
    if (end < 0) return ['Are you sure?', message];
    return [message.slice(0, end + 1), message.slice(end + 1).trim() || null];
}

/** Registers the one dialog that answers confirm(); AppLayout mounts it. */
export function onConfirmRequest(listener: ((request: ConfirmRequest) => void) | null) {
    show = listener;
}

/**
 * An in-panel replacement for window.confirm. Falls back to it where no layout is mounted. `wait` is for
 * what destroys data against the hub's advice: 8 seconds.
 */
export function confirm(message: string, { action = 'Confirm', danger = true, wait = 0 } = {}): Promise<boolean> {
    if (!show) {
        return Promise.resolve(window.confirm(message));
    }
    const listener = show;

    asking = true;

    return new Promise((resolve) =>
        listener({
            message,
            action,
            danger,
            wait,
            resolve: (confirmed) => {
                asking = false;
                resolve(confirmed);
            },
        }),
    );
}

/**
 * For a <Form onBefore>, which must answer synchronously: cancel the first submit,
 * ask, and on yes submit again and let that one through.
 */
export function confirmFirst(message: string, submit: () => void, options?: { action?: string }) {
    return () => {
        if (approved) {
            approved = false;

            return true;
        }
        void confirm(message, options).then((yes) => {
            if (yes) {
                approved = true;
                submit();
            }
        });

        return false;
    };
}
