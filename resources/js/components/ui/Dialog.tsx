import { useRef } from 'react';
import type { ReactNode } from 'react';

import {
    Dialog as BaseDialog,
    DialogClose,
    DialogContent,
    DialogDescription,
    DialogTitle,
} from '@/components/ui/base/dialog';
import Icon from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

/** A modal with a title and a close button; focus is trapped and Escape or an outside click closes it. */
export default function Dialog({
    open,
    onClose,
    title,
    icon,
    description,
    wide = false,
    finalFocus = true,
    children,
}: {
    open: boolean;
    onClose: () => void;
    title: string;
    /** Shown before the title. */
    icon?: ReactNode;
    /** A line under the title that the dialog is described by. */
    description?: ReactNode;
    /** Room for a code editor. */
    wide?: boolean;
    /** Where focus goes when it closes; by default the control that opened it. */
    finalFocus?: boolean | (() => HTMLElement | boolean | null);
    children: ReactNode;
}) {
    const panel = useRef<HTMLDivElement>(null);

    return (
        <BaseDialog open={open} onOpenChange={(next) => !next && onClose()}>
            <DialogContent
                ref={panel}
                className={cn('space-y-4', wide && 'max-w-2xl')}
                finalFocus={finalFocus}
                // Start on the marked control or the first field, not the close button.
                initialFocus={() =>
                    panel.current?.querySelector<HTMLElement>(
                        '[data-autofocus], input:not([type="hidden"]):not(:disabled), select, textarea',
                    ) ?? true
                }
            >
                <div className="flex items-start gap-3">
                    {icon}
                    <div className="min-w-0 flex-1 space-y-0.5 self-center">
                        <DialogTitle>{title}</DialogTitle>
                        {description && <DialogDescription>{description}</DialogDescription>}
                    </div>
                    <DialogClose
                        aria-label="Close"
                        className="tap -mt-1 -mr-2 justify-center p-1.5 text-fg-muted hover:bg-surface-2 hover:text-fg"
                    >
                        <Icon name="close" />
                    </DialogClose>
                </div>
                {children}
            </DialogContent>
        </BaseDialog>
    );
}
