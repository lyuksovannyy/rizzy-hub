import { usePage } from '@inertiajs/react';
import { useState } from 'react';

import Icon from '@/components/ui/Icon';
import { nextFlash } from '@/lib/flash';
import { cn } from '@/lib/utils';

/** The answer to what was just done. It sticks below the top bar, because the button may be far down a list. */
export default function Flash() {
    const { flash, url } = usePage();
    const [before, setState] = useState(() => nextFlash(null, flash, url));
    const state = nextFlash(before, flash, url);
    if (state !== before) setState(state);
    if (!state.message) return null;

    return (
        <div
            data-flash
            key={state.message.toast ?? state.message.error}
            className="sticky top-16 z-5 flex animate-fade items-start rounded-lg bg-panel shadow-overlay"
        >
            <div className="min-w-0 flex-1 space-y-2">
                <Message tone="success">{state.message.toast}</Message>
                <Message tone="danger">{state.message.error}</Message>
            </div>
            <button
                type="button"
                aria-label="Close this message"
                onClick={() => setState({ ...state, message: null })}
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
