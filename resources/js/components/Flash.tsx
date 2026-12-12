import { usePage } from '@inertiajs/react';

export default function Flash() {
    const { toast, error } = usePage().flash as Record<string, unknown>;

    return (
        <div className="space-y-2">
            {typeof toast === 'string' && toast !== '' && (
                <div
                    role="status"
                    className="rounded-lg border border-emerald-900 bg-emerald-950/60 px-3 py-2 text-sm text-emerald-200 whitespace-pre-line"
                >
                    {toast}
                </div>
            )}
            {typeof error === 'string' && error !== '' && (
                <div
                    role="alert"
                    className="rounded-lg border border-red-900 bg-red-950/60 px-3 py-2 text-sm text-red-200 whitespace-pre-line"
                >
                    {error}
                </div>
            )}
        </div>
    );
}
