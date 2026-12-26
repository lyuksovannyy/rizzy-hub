import { Dialog as DialogPrimitive } from '@base-ui/react/dialog';

import { cn } from '@/lib/utils';

function Sheet(props: DialogPrimitive.Root.Props) {
    return <DialogPrimitive.Root data-slot="sheet" {...props} />;
}

function SheetTrigger(props: DialogPrimitive.Trigger.Props) {
    return <DialogPrimitive.Trigger data-slot="sheet-trigger" {...props} />;
}

/** A phone's stand-in for a popover: a panel that slides up from the bottom edge, within thumb's reach. */
function SheetContent({ className, ...props }: DialogPrimitive.Popup.Props) {
    return (
        <DialogPrimitive.Portal>
            <DialogPrimitive.Backdrop className="fixed inset-0 z-50 bg-black/60 transition-opacity duration-(--motion-base) ease-out data-ending-style:opacity-0 data-ending-style:duration-(--motion-exit) data-starting-style:opacity-0" />
            <DialogPrimitive.Popup
                data-slot="sheet-content"
                className={cn(
                    'popover fixed inset-x-0 bottom-0 z-50 max-h-[85dvh] overflow-y-auto overscroll-contain rounded-t-2xl border-x-0 border-b-0 text-sm outline-none transition-[translate,opacity] duration-(--motion-slow) ease-[var(--ease-drawer)] motion-safe:data-ending-style:translate-y-full data-ending-style:duration-(--motion-base) motion-safe:data-starting-style:translate-y-full motion-reduce:data-ending-style:opacity-0 motion-reduce:data-starting-style:opacity-0',
                    className,
                )}
                {...props}
            />
        </DialogPrimitive.Portal>
    );
}

function SheetTitle({ className, ...props }: DialogPrimitive.Title.Props) {
    return <DialogPrimitive.Title className={cn('text-[0.9375rem]/6 font-semibold text-fg', className)} {...props} />;
}

function SheetClose(props: DialogPrimitive.Close.Props) {
    return <DialogPrimitive.Close data-slot="sheet-close" {...props} />;
}

export { Sheet, SheetClose, SheetContent, SheetTitle, SheetTrigger };
