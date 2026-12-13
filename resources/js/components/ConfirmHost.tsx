import { useEffect, useState } from 'react';

import Dialog from '@/components/ui/Dialog';
import { onConfirmRequest } from '@/lib/confirm';
import type { ConfirmRequest } from '@/lib/confirm';

export default function ConfirmHost() {
    const [request, setRequest] = useState<ConfirmRequest | null>(null);

    useEffect(() => {
        onConfirmRequest(setRequest);

        return () => onConfirmRequest(null);
    }, []);

    const answer = (confirmed: boolean) => {
        request?.resolve(confirmed);
        setRequest(null);
    };

    return (
        <Dialog open={request !== null} onClose={() => answer(false)} title="Are you sure?">
            <p className="text-sm text-fg-muted">{request?.message}</p>
            <div className="flex justify-end gap-2">
                <button type="button" className="btn-ghost" onClick={() => answer(false)}>
                    Cancel
                </button>
                <button
                    type="button"
                    data-autofocus
                    className={request?.danger ? 'btn-danger' : 'btn'}
                    onClick={() => answer(true)}
                >
                    {request?.action}
                </button>
            </div>
        </Dialog>
    );
}
