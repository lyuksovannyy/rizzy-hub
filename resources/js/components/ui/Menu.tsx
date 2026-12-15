import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { KeyboardEvent as ReactKeyboardEvent, ReactNode } from 'react';
import { createPortal } from 'react-dom';

import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';

const items = (menu: HTMLElement | null) =>
    Array.from(menu?.querySelectorAll<HTMLElement>('[role="menuitem"]:not(:disabled)') ?? []);

const GAP = 4;
const EXIT_MS = 100;

/**
 * Where the open menu sits: under the trigger's right edge, or above it when there is no room
 * below. It is fixed to the viewport, so a scrolling card or table never clips it.
 */
function place(trigger: HTMLElement, menu: HTMLElement) {
    const anchor = trigger.getBoundingClientRect();
    const below = window.innerHeight - anchor.bottom;
    const up = below < menu.offsetHeight + GAP && anchor.top > below;

    menu.style.right = `${Math.max(8, window.innerWidth - anchor.right)}px`;
    menu.style.top = up ? '' : `${anchor.bottom + GAP}px`;
    menu.style.bottom = up ? `${window.innerHeight - anchor.top + GAP}px` : '';
    menu.style.transformOrigin = up ? 'bottom right' : 'top right';
}

/**
 * A small dropdown: opens with focus on its first item, arrow keys move between items,
 * Escape closes it and puts focus back on the trigger; outside clicks and Tab close it too.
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
    const [leaving, setLeaving] = useState(false);
    const button = useRef<HTMLButtonElement>(null);
    const menu = useRef<HTMLDivElement>(null);

    const close = (refocus = true) => {
        setOpen(false);
        setLeaving(true);
        if (refocus) button.current?.focus();
    };

    useEffect(() => {
        if (!leaving) return;
        const done = window.setTimeout(() => setLeaving(false), EXIT_MS);
        return () => window.clearTimeout(done);
    }, [leaving]);

    useLayoutEffect(() => {
        if (!open || !button.current || !menu.current) return;
        const trigger = button.current;
        const panel = menu.current;
        const reposition = () => place(trigger, panel);
        reposition();
        items(panel)[0]?.focus({ preventScroll: true });

        const onPointer = (event: PointerEvent) => {
            const target = event.target as Node;
            if (!trigger.contains(target) && !panel.contains(target)) close(false);
        };
        document.addEventListener('pointerdown', onPointer);
        window.addEventListener('resize', reposition);
        window.addEventListener('scroll', reposition, true);
        return () => {
            document.removeEventListener('pointerdown', onPointer);
            window.removeEventListener('resize', reposition);
            window.removeEventListener('scroll', reposition, true);
        };
    }, [open]);

    const onKeyDown = (event: ReactKeyboardEvent) => {
        const list = items(menu.current);
        const index = list.indexOf(document.activeElement as HTMLElement);
        const focus = (next: number) => list[(next + list.length) % list.length]?.focus();

        switch (event.key) {
            case 'Escape':
                event.preventDefault();
                close();
                break;
            case 'Tab':
                close(false);
                break;
            case 'ArrowDown':
                event.preventDefault();
                focus(index + 1);
                break;
            case 'ArrowUp':
                event.preventDefault();
                focus(index - 1);
                break;
            case 'Home':
                event.preventDefault();
                focus(0);
                break;
            case 'End':
                event.preventDefault();
                focus(list.length - 1);
                break;
        }
    };

    // Inside a modal <dialog>, only the dialog's subtree is interactive, so the menu stays in it.
    const host = button.current?.closest('dialog') ?? (typeof document === 'undefined' ? null : document.body);

    return (
        <>
            <button
                ref={button}
                type="button"
                aria-label={label}
                aria-haspopup="menu"
                aria-expanded={open}
                onClick={(event) => {
                    event.preventDefault();
                    event.stopPropagation();
                    if (open) close(false);
                    else setOpen(true);
                }}
                onKeyDown={(event) => {
                    if (event.key === 'ArrowDown' && !open) {
                        event.preventDefault();
                        setOpen(true);
                    }
                }}
                className={
                    trigger
                        ? primary
                            ? 'btn'
                            : 'btn-ghost'
                        : 'tap justify-center p-1.5 text-fg-muted hover:bg-surface-2 hover:text-fg aria-expanded:bg-surface-2 aria-expanded:text-fg'
                }
            >
                {trigger ?? <Icon name="more" />}
            </button>
            {(open || leaving) &&
                host &&
                createPortal(
                    <div
                        ref={menu}
                        role="menu"
                        aria-label={label}
                        onKeyDown={onKeyDown}
                        data-closed={open ? undefined : ''}
                        className="menu-panel fixed z-40 max-h-[min(24rem,calc(100dvh-1rem))] max-w-[calc(100vw-1rem)] min-w-44 overflow-y-auto overscroll-contain rounded-[calc(var(--radius-md)+0.25rem)] bg-surface p-1 text-sm"
                        onClick={(event) => event.stopPropagation()}
                    >
                        {children(() => close())}
                    </div>,
                    host,
                )}
        </>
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
        <button
            type="button"
            role="menuitem"
            tabIndex={-1}
            onClick={onSelect}
            className={`group flex w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left focus:outline-none ${
                danger ? 'text-danger focus:bg-danger/10' : 'text-fg focus:bg-surface-2'
            } ${danger ? 'hover:bg-danger/10' : 'hover:bg-surface-2'}`}
        >
            {icon && (
                <Icon
                    name={icon}
                    className={`${hint ? 'self-start pt-0.5' : ''} ${danger ? '' : 'text-fg-subtle group-hover:text-fg group-focus:text-fg'}`}
                />
            )}
            {hint ? (
                <span className="min-w-0">
                    <span className="block">{children}</span>
                    <span className="block text-xs text-fg-muted">{hint}</span>
                </span>
            ) : (
                children
            )}
        </button>
    );
}

/** A hairline between groups of items. */
export function MenuSeparator() {
    return <div role="separator" className="-mx-1 my-1 h-px bg-line" />;
}
