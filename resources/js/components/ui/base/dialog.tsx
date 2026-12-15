import { Dialog as DialogPrimitive } from '@base-ui/react/dialog';

import { cn } from '@/lib/utils';

function Dialog(props: DialogPrimitive.Root.Props) {
    return <DialogPrimitive.Root data-slot="dialog" {...props} />;
}

function DialogClose(props: DialogPrimitive.Close.Props) {
    return <DialogPrimitive.Close data-slot="dialog-close" {...props} />;
}

/** Headless UI's DialogPanel: a frosted rounded-xl panel that scales up from 95% over a dimmed page. */
function DialogContent({ className, ...props }: DialogPrimitive.Popup.Props) {
    return (
        <DialogPrimitive.Portal>
            <DialogPrimitive.Backdrop
                data-slot="dialog-overlay"
                className="fixed inset-0 z-50 bg-black/40 backdrop-blur-[2px] transition-opacity duration-(--motion-base) ease-out data-ending-style:opacity-0 data-ending-style:duration-(--motion-exit) data-starting-style:opacity-0"
            />
            <DialogPrimitive.Viewport className="fixed inset-0 z-50 flex items-center justify-center overflow-y-auto p-4">
                <DialogPrimitive.Popup
                    data-slot="dialog-content"
                    className={cn(
                        'popover w-full max-w-md overscroll-contain rounded-xl p-6 outline-none transition-[opacity,scale] duration-(--motion-base) ease-out data-ending-style:scale-95 data-ending-style:opacity-0 data-ending-style:duration-(--motion-exit) data-starting-style:scale-95 data-starting-style:opacity-0',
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
            className={cn('text-base/7 font-medium text-fg', className)}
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
