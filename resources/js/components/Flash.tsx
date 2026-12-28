import { usePage } from '@inertiajs/react';
import { useState } from 'react';

import Icon from '@/components/ui/Icon';
import { forgetLost, useLost } from '@/lib/connection';
import { nextFlash } from '@/lib/flash';
import { cn } from '@/lib/utils';

/** The answer to what was just done. It sticks below the top bar, because the button may be far down a list. */
export default function Flash() {
    const { flash, url } = usePage();
    const [before, setState] = useState(() => nextFlash(null, flash, url));
    const state = nextFlash(before, flash, url);
    if (state !== before) setState(state);
    const lost = useLost();
    const toast = state.message?.toast ?? null;
    const error = lost ?? state.message?.error ?? null;
    const close = () => {
        setState({ ...state, message: null });
        forgetLost();
    };

    return (
        <>
            {/* Always there, because a live region that arrives with its text already in it may not be read out. */}
            <div role="status" className="contents">
                {toast && !error && (
                    <Message key={toast} tone="success" onClose={close}>
                        {toast}
                    </Message>
                )}
            </div>
            {error && (
                <Message key={error} tone="danger" onClose={close}>
                    {toast && !lost ? `${toast}\n${error}` : error}
                </Message>
            )}
        </>
    );
}

function Message({ tone, onClose, children }: { tone: 'success' | 'danger'; onClose: () => void; children: string }) {
    return (
        <div data-flash className="sticky top-16 z-5 mb-6 animate-fade rounded-lg bg-panel shadow-overlay">
            <div
                role={tone === 'danger' ? 'alert' : undefined}
                className={cn(
                    'max-h-[max(12rem,50dvh)] overflow-y-auto rounded-lg border py-2 pr-11 pl-3 text-sm wrap-anywhere whitespace-pre-line',
                    tone === 'danger'
                        ? 'border-danger/40 bg-danger/10 text-danger'
                        : 'border-success/40 bg-success/10 text-success',
                )}
            >
                {children}
            </div>
            <button
                type="button"
                aria-label="Close this message"
                onClick={onClose}
                className="tap absolute top-0.5 right-0.5 justify-center p-2 text-fg-muted hover:text-fg"
            >
                <Icon name="close" size={14} />
            </button>
        </div>
    );
}
