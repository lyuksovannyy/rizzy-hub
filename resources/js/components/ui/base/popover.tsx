import { Popover as PopoverPrimitive } from '@base-ui/react/popover';

import { cn } from '@/lib/utils';

function Popover(props: PopoverPrimitive.Root.Props) {
    return <PopoverPrimitive.Root data-slot="popover" {...props} />;
}

function PopoverTrigger(props: PopoverPrimitive.Trigger.Props) {
    return <PopoverPrimitive.Trigger data-slot="popover-trigger" {...props} />;
}

/** Room for controls beside their trigger; looks and moves like a menu, but Tab walks through it. */
function PopoverContent({
    align = 'start',
    side = 'bottom',
    sideOffset = 4,
    backdrop = false,
    className,
    ...props
}: PopoverPrimitive.Popup.Props &
    Pick<PopoverPrimitive.Positioner.Props, 'align' | 'side' | 'sideOffset'> & {
        /** A press outside closes only this, and reaches nothing under it, such as the dialog it is in. */
        backdrop?: boolean;
    }) {
    return (
        <PopoverPrimitive.Portal>
            {backdrop && <PopoverPrimitive.Backdrop className="fixed inset-0 z-50" />}
            <PopoverPrimitive.Positioner
                className="z-50 outline-none"
                align={align}
                side={side}
                sideOffset={sideOffset}
                collisionPadding={8}
            >
                <PopoverPrimitive.Popup
                    data-slot="popover-content"
                    className={cn(
                        'popover max-h-(--available-height) w-80 max-w-[calc(100vw-1rem)] origin-(--transform-origin) overflow-y-auto overscroll-contain rounded-[calc(var(--radius)*1.75)] p-4 text-sm outline-none transition-[opacity,scale] duration-(--motion-fast) ease-out-soft data-ending-style:scale-95 data-ending-style:opacity-0 data-ending-style:duration-(--motion-exit) data-starting-style:scale-95 data-starting-style:opacity-0',
                        className,
                    )}
                    {...props}
                />
            </PopoverPrimitive.Positioner>
        </PopoverPrimitive.Portal>
    );
}

function PopoverClose(props: PopoverPrimitive.Close.Props) {
    return <PopoverPrimitive.Close data-slot="popover-close" {...props} />;
}

export { Popover, PopoverClose, PopoverContent, PopoverTrigger };
