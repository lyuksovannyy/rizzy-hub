import { useEffect, useId, useRef } from 'react';
import type { ReactNode } from 'react';

import Icon from '@/components/ui/Icon';

/** A modal on the native <dialog>, which brings focus trapping and Escape to close. */
export default function Dialog({
    open,
    onClose,
    title,
    wide = false,
    children,
}: {
    open: boolean;
    onClose: () => void;
    title: string;
    /** Room for a code editor. */
    wide?: boolean;
    children: ReactNode;
}) {
    const dialog = useRef<HTMLDialogElement>(null);
    const titleId = useId();

    useEffect(() => {
        if (open && !dialog.current?.open) {
            dialog.current?.showModal();
            // showModal focuses the close button; start on the marked control or the first field instead.
            dialog.current
                ?.querySelector<HTMLElement>(
                    '[data-autofocus], input:not([type="hidden"]):not(:disabled), select, textarea',
                )
                ?.focus();
        } else if (!open && dialog.current?.open) {
            dialog.current.close();
        }
    }, [open]);

    return (
        <dialog
            ref={dialog}
            onClose={onClose}
            onClick={(event) => event.target === dialog.current && onClose()}
            aria-labelledby={titleId}
            className={`m-auto w-full ${wide ? 'max-w-2xl' : 'max-w-md'} animate-pop rounded-xl border border-line bg-surface p-0 text-fg shadow-2xl shadow-black/30 backdrop:animate-fade backdrop:bg-black/50`}
        >
            {open && (
                <div className="space-y-4 p-5">
                    <div className="flex items-center">
                        <h2 id={titleId} className="font-semibold">
                            {title}
                        </h2>
                        <button
                            type="button"
                            aria-label="Close"
                            onClick={onClose}
                            className="tap ml-auto justify-center p-1 text-fg-muted hover:bg-surface-2 hover:text-fg"
                        >
                            <Icon name="close" />
                        </button>
                    </div>
                    {children}
                </div>
            )}
        </dialog>
    );
}
