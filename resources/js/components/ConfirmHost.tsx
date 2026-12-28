import { useEffect, useId, useRef, useState } from 'react';

import Dialog from '@/components/ui/Dialog';
import WaitButton from '@/components/ui/WaitButton';
import { onConfirmRequest, splitQuestion } from '@/lib/confirm';
import type { ConfirmRequest } from '@/lib/confirm';

export default function ConfirmHost() {
    const [request, setRequest] = useState<ConfirmRequest | null>(null);
    // The words stay while the dialog fades out.
    const last = useRef<ConfirmRequest | null>(null);
    if (request) last.current = request;
    const { message = '', action = '', danger, wait = 0 } = last.current ?? {};
    const [question, consequence] = splitQuestion(message);
    const cost = useId();

    useEffect(() => {
        onConfirmRequest(setRequest);

        return () => {
            onConfirmRequest(null);
            // The page went away with its question unanswered.
            last.current?.resolve(false);
        };
    }, []);

    const answer = (confirmed: boolean) => {
        request?.resolve(confirmed);
        setRequest(null);
    };

    return (
        <Dialog
            open={request !== null}
            onClose={() => answer(false)}
            title={question}
            description={consequence && <span id={cost}>{consequence}</span>}
            alert
        >
            <div className="flex justify-end gap-2">
                {/* Enter on a destructive question must not confirm it, so focus starts on Cancel. */}
                <button
                    type="button"
                    data-autofocus={danger || undefined}
                    className="btn-ghost"
                    onClick={() => answer(false)}
                >
                    Cancel
                </button>
                {wait > 0 ? (
                    <WaitButton
                        seconds={wait}
                        resetKey={message}
                        describedBy={consequence ? cost : undefined}
                        onClick={() => answer(true)}
                    >
                        {action}
                    </WaitButton>
                ) : (
                    <button
                        type="button"
                        data-autofocus={danger ? undefined : true}
                        className={danger ? 'btn-danger' : 'btn'}
                        onClick={() => answer(true)}
                    >
                        {action}
                    </button>
                )}
            </div>
        </Dialog>
    );
}
