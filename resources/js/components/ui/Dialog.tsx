import { useRef } from 'react';
import type { ReactNode } from 'react';

import { Dialog as BaseDialog, DialogClose, DialogContent, DialogTitle } from '@/components/ui/base/dialog';
import Icon from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

/** A modal with a title and a close button; focus is trapped and Escape or an outside click closes it. */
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
    const panel = useRef<HTMLDivElement>(null);

    return (
        <BaseDialog open={open} onOpenChange={(next) => !next && onClose()}>
            <DialogContent
                ref={panel}
                className={cn('space-y-4', wide && 'max-w-2xl')}
                // Start on the marked control or the first field, not the close button.
                initialFocus={() =>
                    panel.current?.querySelector<HTMLElement>(
                        '[data-autofocus], input:not([type="hidden"]):not(:disabled), select, textarea',
                    ) ?? true
                }
            >
                <div className="flex items-center gap-2">
                    <DialogTitle>{title}</DialogTitle>
                    <DialogClose
                        aria-label="Close"
                        className="tap -mr-2 ml-auto justify-center p-1.5 text-fg-muted hover:bg-surface-2 hover:text-fg"
                    >
                        <Icon name="close" />
                    </DialogClose>
                </div>
                {children}
            </DialogContent>
        </BaseDialog>
    );
}
