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
import { confirm, isAsking } from '@/lib/confirm';
import { useLost } from '@/lib/connection';
import { cn } from '@/lib/utils';

type Control = HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement;

/** What someone fills in. A search is not worth a question, and neither is a password alone. */
const typedInto = 'input:not([type="search"], [type="password"], [type="hidden"], [type="file"]), textarea, select';

/**
 * A modal with a title and a close button; focus is trapped and Escape or an outside click closes it.
 * Those two are also slips, so they ask first when something was typed; Cancel and the close button don't.
 */
export default function Dialog({
    open,
    onClose,
    title,
    icon,
    description,
    wide = false,
    alert = false,
    instant = false,
    dirty = false,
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
    /** A question that must be answered, read out with its description. */
    alert?: boolean;
    /** Opened with a shortcut, so nothing moves or fades. */
    instant?: boolean;
    /** Something was changed that no typed-in control shows: chips, an icon, text in a code editor. */
    dirty?: boolean;
    /** Where focus goes when it closes; by default the control that opened it. */
    finalFocus?: boolean | (() => HTMLElement | boolean | null);
    children: ReactNode;
}) {
    const panel = useRef<HTMLDivElement>(null);
    const lost = useLost();
    /** Each control the reader has been in, and what it held before. */
    const before = useRef(new Map<Control, string>());

    const leave = async (reason: string) => {
        if (reason !== 'close-press' && !alert) {
            // Escape answers the question on top, not the dialog that asked it.
            if (isAsking()) return;
            const typed = [...before.current].some(
                ([control, value]) => control.isConnected && control.value !== value,
            );
            if ((dirty || typed) && !(await confirm('Discard what you typed?', { action: 'Discard' }))) return;
        }
        onClose();
    };

    return (
        <BaseDialog
            open={open}
            onOpenChange={(next, { reason }) => {
                if (!next) void leave(reason);
            }}
        >
            <DialogContent
                ref={panel}
                role={alert ? 'alertdialog' : 'dialog'}
                onFocusCapture={({ target }) => {
                    if (target.matches(typedInto) && !before.current.has(target as unknown as Control)) {
                        before.current.set(target as unknown as Control, (target as unknown as Control).value);
                    }
                }}
                instant={instant}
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
                        {description && (
                            // What a question costs is what must be read before it is answered.
                            <DialogDescription className={cn(alert && 'text-fg')}>{description}</DialogDescription>
                        )}
                    </div>
                    <DialogClose
                        aria-label="Close"
                        className="tap -mt-1 -mr-2 justify-center p-1.5 text-fg-muted hover:bg-surface-2 hover:text-fg"
                    >
                        <Icon name="close" />
                    </DialogClose>
                </div>
                {lost && !alert && (
                    <p role="alert" className="error mt-0">
                        {lost}
                    </p>
                )}
                {children}
            </DialogContent>
        </BaseDialog>
    );
}
