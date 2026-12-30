import { Dialog as DialogPrimitive } from '@base-ui/react/dialog';

import { cn } from '@/lib/utils';

function Dialog(props: DialogPrimitive.Root.Props) {
    return <DialogPrimitive.Root data-slot="dialog" {...props} />;
}

function DialogClose(props: DialogPrimitive.Close.Props) {
    return <DialogPrimitive.Close data-slot="dialog-close" {...props} />;
}

/** The viewport's `p-4`. */
const GAP = 16;

/** What the reader does in a dialog. The code editor sends no `input`. */
const acts = ['input', 'keydown', 'pointerdown', 'click'] as const;

/** Where somebody types. The code editor's is a text box of its own. */
const fields = 'input, textarea, select, [role="textbox"]';

/**
 * Keeps the top of a dialog where it is once something was typed or pressed in it, so that a line under a
 * field doesn't move the field. Until then it is centred, however late its content comes. It goes up only
 * while no field has the focus, and then as far as its end would leave the window, not where it is too high
 * for that anyway. A window of another height centres it again.
 */
export function holdTop(viewport: HTMLElement | null) {
    const popup = viewport?.querySelector<HTMLElement>('[data-slot="dialog-content"]');
    if (!viewport || !popup) return;
    let isHeld = false;
    let room = 0;
    let top = 0;
    const observer = new ResizeObserver(() => {
        const isSameWindow = room === viewport.clientHeight;
        room = viewport.clientHeight;
        const lowest = room - GAP - popup.offsetHeight;
        const isTyping = popup.contains(document.activeElement) && document.activeElement?.matches(fields);
        const held = isTyping || lowest < GAP ? top : Math.min(top, lowest);
        popup.style.marginBlock = isHeld && isSameWindow ? `${held - GAP}px auto` : '';
        // Where it is laid out, whatever scale it is drawn at while it opens.
        top = popup.offsetTop;
    });
    const hold = () => {
        if (isHeld) return;
        isHeld = true;
        top = popup.offsetTop;
        // Before it grows: whoever scrolls to what just came measures it where it stays.
        popup.style.marginBlock = `${top - GAP}px auto`;
    };
    observer.observe(viewport);
    observer.observe(popup);
    acts.forEach((act) => popup.addEventListener(act, hold, true));
    return () => {
        observer.disconnect();
        acts.forEach((act) => popup.removeEventListener(act, hold, true));
    };
}

/** A frosted rounded-2xl panel that scales up from 95% over a dimmed page. */
function DialogContent({ className, instant, ...props }: DialogPrimitive.Popup.Props & { instant?: boolean }) {
    return (
        <DialogPrimitive.Portal>
            <DialogPrimitive.Backdrop
                data-slot="dialog-overlay"
                className={cn(
                    'fixed inset-0 z-50 bg-black/60 backdrop-blur-[2px] transition-opacity duration-(--motion-base) ease-out data-ending-style:opacity-0 data-ending-style:duration-(--motion-exit) data-starting-style:opacity-0',
                    instant && 'transition-none',
                )}
            />
            <DialogPrimitive.Viewport
                ref={holdTop}
                className="fixed inset-0 z-50 flex items-center justify-center overflow-y-auto p-4"
            >
                <DialogPrimitive.Popup
                    data-slot="dialog-content"
                    className={cn(
                        'popover m-auto w-full max-w-md overscroll-contain rounded-2xl p-5 outline-none transition-[opacity,scale] duration-(--motion-base) ease-out data-ending-style:scale-95 data-ending-style:opacity-0 data-ending-style:duration-(--motion-exit) data-starting-style:scale-95 data-starting-style:opacity-0',
                        instant && 'transition-none',
                        className,
                    )}
                    {...props}
                />
            </DialogPrimitive.Viewport>
        </DialogPrimitive.Portal>
    );
}

function DialogTitle({ className, ...props }: DialogPrimitive.Title.Props) {
    return (
        <DialogPrimitive.Title
            data-slot="dialog-title"
            className={cn('text-[0.9375rem]/6 font-semibold text-fg', className)}
            {...props}
        />
    );
}

function DialogDescription({ className, ...props }: DialogPrimitive.Description.Props) {
    return (
        <DialogPrimitive.Description
            data-slot="dialog-description"
            className={cn('text-sm/6 text-fg-muted', className)}
            {...props}
        />
    );
}

export { Dialog, DialogClose, DialogContent, DialogDescription, DialogTitle };
