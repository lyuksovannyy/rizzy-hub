import { Menu as MenuPrimitive } from '@base-ui/react/menu';

import { cn } from '@/lib/utils';

function DropdownMenu(props: MenuPrimitive.Root.Props) {
    return <MenuPrimitive.Root data-slot="dropdown-menu" {...props} />;
}

function DropdownMenuTrigger(props: MenuPrimitive.Trigger.Props) {
    return <MenuPrimitive.Trigger data-slot="dropdown-menu-trigger" {...props} />;
}

/** Headless UI's MenuItems: frosted, a hairline edge, scales in from the trigger in 100ms. */
function DropdownMenuContent({
    align = 'end',
    side = 'bottom',
    sideOffset = 4,
    className,
    ...props
}: MenuPrimitive.Popup.Props & Pick<MenuPrimitive.Positioner.Props, 'align' | 'side' | 'sideOffset'>) {
    return (
        <MenuPrimitive.Portal>
            <MenuPrimitive.Positioner
                className="z-50 outline-none"
                align={align}
                side={side}
                sideOffset={sideOffset}
                collisionPadding={8}
            >
                <MenuPrimitive.Popup
                    data-slot="dropdown-menu-content"
                    className={cn(
                        'popover max-h-[min(24rem,var(--available-height))] max-w-[calc(100vw-1rem)] min-w-52 origin-(--transform-origin) overflow-y-auto overscroll-contain rounded-[calc(var(--radius)*1.75)] p-1 text-[13px]/6 outline-none transition-[opacity,scale] duration-100 ease-out data-ending-style:scale-95 data-ending-style:opacity-0 data-starting-style:scale-95 data-starting-style:opacity-0',
                        className,
                    )}
                    {...props}
                />
            </MenuPrimitive.Positioner>
        </MenuPrimitive.Portal>
    );
}

function DropdownMenuItem({
    className,
    variant = 'default',
    ...props
}: MenuPrimitive.Item.Props & { variant?: 'default' | 'destructive' }) {
    return (
        <MenuPrimitive.Item
            data-slot="dropdown-menu-item"
            data-variant={variant}
            className={cn(
                'group flex w-full cursor-default items-center gap-2 rounded-lg px-2.5 py-1 text-left outline-none select-none data-disabled:opacity-50 data-highlighted:bg-hover',
                variant === 'destructive' ? 'text-danger data-highlighted:bg-danger/10' : 'text-fg',
                className,
            )}
            {...props}
        />
    );
}

function DropdownMenuSeparator({ className, ...props }: MenuPrimitive.Separator.Props) {
    return (
        <MenuPrimitive.Separator
            data-slot="dropdown-menu-separator"
            className={cn('-mx-1 my-1 h-px bg-line', className)}
            {...props}
        />
    );
}

function DropdownMenuShortcut({ className, ...props }: React.ComponentProps<'kbd'>) {
    return (
        <kbd
            data-slot="dropdown-menu-shortcut"
            className={cn('ml-auto hidden font-sans text-xs text-fg-muted group-data-highlighted:inline', className)}
            {...props}
        />
    );
}

export {
    DropdownMenu,
    DropdownMenuTrigger,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuSeparator,
    DropdownMenuShortcut,
};
