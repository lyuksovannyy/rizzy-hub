import { useEffect, useRef } from 'react';
import type { ReactNode } from 'react';

import Icon from '@/components/ui/Icon';

/** A modal on the native <dialog>, which brings focus trapping and Escape to close. */
export default function Dialog({
    open,
    onClose,
    title,
    children,
}: {
    open: boolean;
    onClose: () => void;
    title: string;
    children: ReactNode;
}) {
    const dialog = useRef<HTMLDialogElement>(null);

    useEffect(() => {
        if (open && !dialog.current?.open) {
            dialog.current?.showModal();
        } else if (!open && dialog.current?.open) {
            dialog.current.close();
        }
    }, [open]);

    return (
        <dialog
            ref={dialog}
            onClose={onClose}
            onClick={(event) => event.target === dialog.current && onClose()}
            className="m-auto w-full max-w-md animate-pop rounded-xl border border-line bg-surface p-0 text-fg shadow-2xl shadow-black/30 backdrop:animate-fade backdrop:bg-black/50"
        >
            {open && (
                <div className="space-y-4 p-5">
                    <div className="flex items-center">
                        <h2 className="font-semibold">{title}</h2>
                        <button
                            type="button"
                            aria-label="Close"
                            onClick={onClose}
                            className="ml-auto rounded-md p-1 text-fg-muted hover:bg-surface-2 hover:text-fg"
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
