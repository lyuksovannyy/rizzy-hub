import { usePage } from '@inertiajs/react';
import { useState } from 'react';

import Icon from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : null);

/** The answer to what was just done. It sticks below the top bar, because the button may be far down a list. */
export default function Flash() {
    const { flash } = usePage();
    const [closed, setClosed] = useState<unknown>(null);
    const { toast, error } = flash as Record<string, unknown>;
    if (closed === flash || (!text(toast) && !text(error))) return null;

    return (
        <div className="sticky top-16 z-5 flex items-start rounded-lg bg-panel shadow-overlay">
            <div className="min-w-0 flex-1 space-y-2">
                <Message tone="success">{text(toast)}</Message>
                <Message tone="danger">{text(error)}</Message>
            </div>
            <button
                type="button"
                aria-label="Close this message"
                onClick={() => setClosed(flash)}
                className="tap absolute top-0.5 right-0.5 justify-center p-2 text-fg-muted hover:text-fg"
            >
                <Icon name="close" size={14} />
            </button>
        </div>
    );
}

function Message({ tone, children }: { tone: 'success' | 'danger'; children: string | null }) {
    if (!children) return null;

    return (
        <div
            role={tone === 'danger' ? 'alert' : 'status'}
            className={cn(
                'max-h-48 overflow-y-auto rounded-lg border py-2 pr-11 pl-3 text-sm wrap-anywhere whitespace-pre-line',
                tone === 'danger'
                    ? 'border-danger/40 bg-danger/10 text-danger'
                    : 'border-success/40 bg-success/10 text-success',
            )}
        >
            {children}
        </div>
    );
}
