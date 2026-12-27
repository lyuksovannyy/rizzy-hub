import { Tooltip as TooltipPrimitive } from '@base-ui/react/tooltip';

import { cn } from '@/lib/utils';

/**
 * A few words about an icon button, on hover and focus. Touch never sees them, so they only repeat what
 * is said elsewhere: the button's `aria-label`, a line under the field.
 */
function Tooltip(props: TooltipPrimitive.Root.Props) {
    return <TooltipPrimitive.Root {...props} />;
}

/** Give the button itself as `render`. */
function TooltipTrigger(props: TooltipPrimitive.Trigger.Props) {
    return <TooltipPrimitive.Trigger data-slot="tooltip-trigger" delay={400} {...props} />;
}

function TooltipContent({
    align = 'center',
    side = 'top',
    sideOffset = 6,
    className,
    ...props
}: TooltipPrimitive.Popup.Props & Pick<TooltipPrimitive.Positioner.Props, 'align' | 'side' | 'sideOffset'>) {
    return (
        <TooltipPrimitive.Portal>
            <TooltipPrimitive.Positioner
                className="z-50 outline-none"
                align={align}
                side={side}
                sideOffset={sideOffset}
                collisionPadding={8}
            >
                <TooltipPrimitive.Popup
                    data-slot="tooltip-content"
                    className={cn(
                        'popover max-w-64 origin-(--transform-origin) rounded-lg px-2.5 py-1.5 text-xs/5 transition-[opacity,scale] duration-(--motion-fast) ease-out-soft data-ending-style:scale-95 data-ending-style:opacity-0 data-ending-style:duration-(--motion-exit) data-starting-style:scale-95 data-starting-style:opacity-0',
                        className,
                    )}
                    {...props}
                />
            </TooltipPrimitive.Positioner>
        </TooltipPrimitive.Portal>
    );
}

export { Tooltip, TooltipContent, TooltipTrigger };
