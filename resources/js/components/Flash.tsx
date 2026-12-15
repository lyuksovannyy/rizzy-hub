import { usePage } from '@inertiajs/react';

export default function Flash() {
    const { toast, error } = usePage().flash as Record<string, unknown>;

    return (
        <div className="space-y-2 empty:hidden">
            {typeof toast === 'string' && toast !== '' && (
                <div
                    role="status"
                    className="rounded-lg border border-success/40 bg-success/10 px-3 py-2 text-sm text-success whitespace-pre-line"
                >
                    {toast}
                </div>
            )}
            {typeof error === 'string' && error !== '' && (
                <div
                    role="alert"
                    className="rounded-lg border border-danger/40 bg-danger/10 px-3 py-2 text-sm text-danger whitespace-pre-line"
                >
                    {error}
                </div>
            )}
        </div>
    );
}
