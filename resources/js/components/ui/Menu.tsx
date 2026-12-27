import { Link } from '@inertiajs/react';
import { useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import { buttonVariants } from '@/components/ui/base/button';
import {
    DropdownMenu,
    DropdownMenuCheckboxItem,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuRadioGroup,
    DropdownMenuRadioItem,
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
    align,
    className,
    children,
}: {
    label: string;
    trigger?: ReactNode;
    /** Styles the trigger as the page's main button. */
    primary?: boolean;
    /** Which edge of the trigger the panel lines up with; its end by default. */
    align?: 'start' | 'end';
    /** Extra classes for the trigger. */
    className?: string;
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
                className={cn(
                    buttonVariants({ variant: trigger ? (primary ? 'default' : 'secondary') : 'plain' }),
                    className,
                )}
            >
                {trigger ?? <Icon name="more" />}
            </DropdownMenuTrigger>
            <DropdownMenuContent align={align} aria-label={label} onClick={(event) => event.stopPropagation()}>
                {children(() => setOpen(false))}
            </DropdownMenuContent>
        </DropdownMenu>
    );
}

/**
 * The same panel without a trigger, for a right click: at the pointer, or under an element when a button
 * or the keyboard opened it. `at` is null while it is closed. The page behind stays in use, so a right
 * click somewhere else moves on to there.
 */
export function ContextMenu({
    at,
    onClose,
    label,
    describedBy,
    className,
    children,
}: {
    at: { x: number; y: number } | HTMLElement | null;
    onClose: () => void;
    label: string;
    /** The id of a text in it that says more about its subject. */
    describedBy?: string;
    className?: string;
    children: ReactNode;
}) {
    // What it showed stays in it while it fades out.
    const last = useRef({ at, label, children });
    if (at) last.current = { at, label, children };
    const shown = last.current;
    const anchor = useMemo(
        () =>
            shown.at && !(shown.at instanceof HTMLElement)
                ? { getBoundingClientRect: pointAt(shown.at.x, shown.at.y) }
                : shown.at,
        [shown.at],
    );

    return (
        <DropdownMenu open={at !== null} onOpenChange={(open) => !open && onClose()} modal={false}>
            <DropdownMenuContent
                anchor={anchor}
                align="start"
                aria-label={shown.label}
                aria-describedby={describedBy}
                className={className}
                onClick={(event) => event.stopPropagation()}
                onKeyDown={(event) => {
                    // Without a trigger there is nothing to tab on from, so the focus would walk into the page
                    // behind the open menu. Closing gives it back to where the menu was opened.
                    if (event.key !== 'Tab') return;
                    event.preventDefault();
                    onClose();
                }}
            >
                {shown.children}
            </DropdownMenuContent>
        </DropdownMenu>
    );
}

const pointAt = (x: number, y: number) => () => DOMRect.fromRect({ x, y, width: 0, height: 0 });

export function MenuItem({
    icon,
    indent = false,
    danger,
    hint,
    href,
    external,
    disabled,
    onSelect,
    children,
}: {
    icon?: IconName;
    /** Without an icon: keeps its place, so the label lines up with those of items that have one. */
    indent?: boolean;
    danger?: boolean;
    /** A second, quieter line under the label. */
    hint?: string;
    /** Goes to a page instead; `external` opens it in a new tab. */
    href?: string;
    external?: boolean;
    disabled?: boolean;
    onSelect?: () => void;
    children: ReactNode;
}) {
    const link = external ? <a href={href} target="_blank" rel="noreferrer" /> : <Link href={href} />;

    return (
        <DropdownMenuItem
            variant={danger ? 'destructive' : 'default'}
            onClick={onSelect}
            disabled={disabled}
            render={href && !disabled ? link : undefined}
        >
            {!icon && indent && <span aria-hidden className="w-4 shrink-0" />}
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

/** An option that turns on and off; the menu stays open. */
export function MenuCheck({
    checked,
    disabled,
    hint,
    onChange,
    children,
}: {
    checked: boolean;
    disabled?: boolean;
    /** Beside the label, e.g. why it can't be turned off. */
    hint?: string;
    onChange: (checked: boolean) => void;
    children: ReactNode;
}) {
    return (
        <DropdownMenuCheckboxItem checked={checked} disabled={disabled} onCheckedChange={onChange}>
            {children}
            {hint && <span className="ml-auto pl-4 text-xs text-fg-muted">{hint}</span>}
        </DropdownMenuCheckboxItem>
    );
}

/** One choice out of a few, under a small heading. Choosing closes the menu, so what it changed is in view. */
export function MenuChoice<V extends string>({
    label,
    value,
    options,
    onChange,
}: {
    label: string;
    value: V;
    options: { value: V; label: string }[];
    onChange: (value: V) => void;
}) {
    return (
        <DropdownMenuRadioGroup aria-label={label} value={value} onValueChange={(next) => onChange(next as V)}>
            <MenuHeading>{label}</MenuHeading>
            {options.map((option) => (
                <DropdownMenuRadioItem key={option.value} value={option.value}>
                    {option.label}
                </DropdownMenuRadioItem>
            ))}
        </DropdownMenuRadioGroup>
    );
}

export function MenuHeading({ children }: { children: ReactNode }) {
    return (
        <div aria-hidden className="px-2.5 pt-1.5 pb-0.5 text-xs font-medium text-fg-muted">
            {children}
        </div>
    );
}

/** A hairline between groups of items. */
export function MenuSeparator() {
    return <DropdownMenuSeparator />;
}
