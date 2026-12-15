import { useState } from 'react';
import type { ReactNode } from 'react';

import { buttonVariants } from '@/components/ui/base/button';
import {
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuSeparator,
    DropdownMenuTrigger,
} from '@/components/ui/base/dropdown-menu';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

/**
 * A small dropdown under its trigger's right edge. Menus sit inside clickable cards, and React
 * events bubble out of portals, so clicks on the trigger and the panel stop here.
 */
export default function Menu({
    label,
    trigger,
    primary = false,
    children,
}: {
    label: string;
    trigger?: ReactNode;
    /** Styles the trigger as the page's main button. */
    primary?: boolean;
    children: (close: () => void) => ReactNode;
}) {
    const [open, setOpen] = useState(false);

    return (
        <DropdownMenu open={open} onOpenChange={setOpen}>
            <DropdownMenuTrigger
                aria-label={label}
                onClick={(event) => {
                    event.preventDefault();
                    event.stopPropagation();
                }}
                className={buttonVariants({ variant: trigger ? (primary ? 'default' : 'secondary') : 'plain' })}
            >
                {trigger ?? <Icon name="more" />}
            </DropdownMenuTrigger>
            <DropdownMenuContent aria-label={label} onClick={(event) => event.stopPropagation()}>
                {children(() => setOpen(false))}
            </DropdownMenuContent>
        </DropdownMenu>
    );
}

export function MenuItem({
    icon,
    danger,
    hint,
    onSelect,
    children,
}: {
    icon?: IconName;
    danger?: boolean;
    /** A second, quieter line under the label. */
    hint?: string;
    onSelect: () => void;
    children: ReactNode;
}) {
    return (
        <DropdownMenuItem variant={danger ? 'destructive' : 'default'} onClick={onSelect}>
            {icon && (
                <Icon
                    name={icon}
                    className={cn(
                        hint && 'self-start pt-1',
                        !danger && 'text-fg-subtle group-data-highlighted:text-fg',
                    )}
                />
            )}
            {hint ? (
                <span className="min-w-0">
                    <span className="block">{children}</span>
                    <span className="block text-xs/5 text-fg-muted">{hint}</span>
                </span>
            ) : (
                children
            )}
        </DropdownMenuItem>
    );
}

/** A hairline between groups of items. */
export function MenuSeparator() {
    return <DropdownMenuSeparator />;
}
