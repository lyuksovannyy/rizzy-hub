export interface ConfirmRequest {
    message: string;
    action: string;
    danger: boolean;
    resolve: (confirmed: boolean) => void;
}

let show: ((request: ConfirmRequest) => void) | null = null;
let approved = false;

/** Registers the one dialog that answers confirm(); AppLayout mounts it. */
export function onConfirmRequest(listener: ((request: ConfirmRequest) => void) | null) {
    show = listener;
}

/** An in-panel replacement for window.confirm. Falls back to it where no layout is mounted. */
export function confirm(message: string, { action = 'Confirm', danger = true } = {}): Promise<boolean> {
    if (!show) {
        return Promise.resolve(window.confirm(message));
    }
    const listener = show;

    return new Promise((resolve) => listener({ message, action, danger, resolve }));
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
