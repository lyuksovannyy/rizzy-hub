import { Menu as MenuPrimitive } from '@base-ui/react/menu';

import Icon from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

function DropdownMenu(props: MenuPrimitive.Root.Props) {
    return <MenuPrimitive.Root data-slot="dropdown-menu" {...props} />;
}

function DropdownMenuTrigger(props: MenuPrimitive.Trigger.Props) {
    return <MenuPrimitive.Trigger data-slot="dropdown-menu-trigger" {...props} />;
}

/** Headless UI's MenuItems: frosted, a hairline edge, scales in from the trigger. */
function DropdownMenuContent({
    align = 'end',
    side = 'bottom',
    sideOffset = 4,
    anchor,
    className,
    ...props
}: MenuPrimitive.Popup.Props & Pick<MenuPrimitive.Positioner.Props, 'align' | 'side' | 'sideOffset' | 'anchor'>) {
    return (
        <MenuPrimitive.Portal>
            <MenuPrimitive.Positioner
                className="z-50 outline-none"
                align={align}
                side={side}
                sideOffset={sideOffset}
                anchor={anchor}
                collisionPadding={8}
            >
                <MenuPrimitive.Popup
                    data-slot="dropdown-menu-content"
                    className={cn(
                        'popover max-h-[min(32rem,var(--available-height))] max-w-[calc(100vw-1rem)] min-w-[min(13rem,calc(100vw-1rem))] origin-(--transform-origin) overflow-y-auto overscroll-contain rounded-[calc(var(--radius)*1.75)] p-1 text-[0.8125rem]/6 outline-none transition-[opacity,scale] duration-(--motion-fast) ease-out-soft data-ending-style:scale-95 data-ending-style:opacity-0 data-ending-style:duration-(--motion-exit) data-starting-style:scale-95 data-starting-style:opacity-0',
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

const choiceClass =
    'group flex w-full cursor-default items-center gap-2 rounded-lg px-2.5 py-1 text-left text-fg outline-none select-none data-disabled:opacity-50 data-highlighted:bg-hover';

/** An option that turns on and off without closing the menu. */
function DropdownMenuCheckboxItem({ className, children, ...props }: MenuPrimitive.CheckboxItem.Props) {
    return (
        <MenuPrimitive.CheckboxItem
            data-slot="dropdown-menu-checkbox-item"
            className={cn(choiceClass, className)}
            {...props}
        >
            <span aria-hidden className="flex size-4 shrink-0 items-center justify-center">
                <MenuPrimitive.CheckboxItemIndicator className="flex">
                    <Icon name="check" size={14} />
                </MenuPrimitive.CheckboxItemIndicator>
            </span>
            {children}
        </MenuPrimitive.CheckboxItem>
    );
}

function DropdownMenuRadioGroup(props: MenuPrimitive.RadioGroup.Props) {
    return <MenuPrimitive.RadioGroup data-slot="dropdown-menu-radio-group" {...props} />;
}

function DropdownMenuRadioItem({ className, children, ...props }: MenuPrimitive.RadioItem.Props) {
    return (
        <MenuPrimitive.RadioItem
            closeOnClick
            data-slot="dropdown-menu-radio-item"
            className={cn(choiceClass, className)}
            {...props}
        >
            <span aria-hidden className="flex size-4 shrink-0 items-center justify-center">
                <MenuPrimitive.RadioItemIndicator className="flex">
                    <Icon name="check" size={14} />
                </MenuPrimitive.RadioItemIndicator>
            </span>
            {children}
        </MenuPrimitive.RadioItem>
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
    DropdownMenuCheckboxItem,
    DropdownMenuRadioGroup,
    DropdownMenuRadioItem,
    DropdownMenuSeparator,
    DropdownMenuShortcut,
};
