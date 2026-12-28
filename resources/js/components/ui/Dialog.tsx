import { createContext, use, useEffect, useLayoutEffect, useRef, useState } from 'react';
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
import { heldBy, pressed, typedInto } from '@/lib/touched';
import { cn } from '@/lib/utils';

/** Whether the dialogs inside are closing, because what they were about is gone. */
const Leaving = createContext(false);

/** A little longer than `--motion-exit`, so the fade is over. */
const EXIT = 200;

/**
 * Draws a dialog that exists only while it has something to be about, and keeps it until it has faded
 * out. Each opening starts afresh.
 */
export function DialogFor<T>({ value, children }: { value: T | null; children: (value: T) => ReactNode }) {
    const [kept, setKept] = useState({ value, gone: value === null, opening: 0 });
    if (value === null ? !kept.gone : kept.gone || value !== kept.value) {
        setKept({
            value: value ?? kept.value,
            gone: value === null,
            opening: kept.opening + (value !== null && kept.gone ? 1 : 0),
        });
    }
    const leaving = kept.gone && kept.value !== null;

    useEffect(() => {
        if (!leaving) return;
        const timer = setTimeout(() => setKept((now) => ({ ...now, value: null })), EXIT);
        return () => clearTimeout(timer);
    }, [leaving]);

    return (
        kept.value !== null && (
            <Leaving key={kept.opening} value={leaving}>
                {children(kept.value)}
            </Leaving>
        )
    );
}

/**
 * A modal with a title and a close button; focus is trapped and Escape or an outside click closes it.
 * Those two are also slips, so they ask first when something was typed or ticked; Cancel and the close button don't.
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
    const leaving = use(Leaving);
    // Drawn closed first: one that was mounted open would have nothing to move in from.
    const [mounted, setMounted] = useState(false);
    useLayoutEffect(() => setMounted(true), []);
    /** Each control the reader may have changed, and what it held before. */
    const before = useRef(new Map<Element, string>());
    const remember = (control: Element) => {
        if (!before.current.has(control)) before.current.set(control, heldBy(control));
    };
    /** A press on a label ticks its box without the focus, so all of them are read before any press or key acts. */
    const rememberPressed = () => panel.current?.querySelectorAll(pressed).forEach(remember);

    const leave = async (reason: string) => {
        if (reason !== 'close-press' && !alert) {
            // Escape answers the question on top, not the dialog that asked it.
            if (isAsking()) return;
            const typed = [...before.current].some(
                ([control, held]) => control.isConnected && heldBy(control) !== held,
            );
            if ((dirty || typed) && !(await confirm('Discard what you typed?', { action: 'Discard' }))) return;
        }
        onClose();
    };

    return (
        <BaseDialog
            open={open && mounted && !leaving}
            onOpenChange={(next, { reason }) => {
                if (!next) void leave(reason);
            }}
        >
            <DialogContent
                ref={panel}
                role={alert ? 'alertdialog' : 'dialog'}
                onFocusCapture={({ target }) => {
                    if (target.matches(typedInto)) remember(target);
                }}
                onPointerDownCapture={rememberPressed}
                onKeyDownCapture={rememberPressed}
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
