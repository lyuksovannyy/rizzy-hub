import { useEffect, useRef, useState } from 'react';
import type { KeyboardEvent as ReactKeyboardEvent, ReactNode } from 'react';

import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';

const items = (menu: HTMLElement | null) =>
    Array.from(menu?.querySelectorAll<HTMLElement>('[role="menuitem"]:not(:disabled)') ?? []);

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
    const root = useRef<HTMLDivElement>(null);
    const button = useRef<HTMLButtonElement>(null);
    const menu = useRef<HTMLDivElement>(null);

    const close = (refocus = true) => {
        setOpen(false);
        if (refocus) button.current?.focus();
    };

    useEffect(() => {
        if (!open) {
            return;
        }
        items(menu.current)[0]?.focus();

        const onPointer = (event: PointerEvent) => {
            if (!root.current?.contains(event.target as Node)) {
                setOpen(false);
            }
        };
        document.addEventListener('pointerdown', onPointer);
        return () => document.removeEventListener('pointerdown', onPointer);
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

    return (
        <div ref={root} className="relative">
            <button
                ref={button}
                type="button"
                aria-label={label}
                aria-haspopup="menu"
                aria-expanded={open}
                onClick={(event) => {
                    event.preventDefault();
                    event.stopPropagation();
                    setOpen((value) => !value);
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
                        : 'tap justify-center p-1.5 text-fg-muted hover:bg-surface-2 hover:text-fg'
                }
            >
                {trigger ?? <Icon name="more" />}
            </button>
            {open && (
                <div
                    ref={menu}
                    role="menu"
                    aria-label={label}
                    onKeyDown={onKeyDown}
                    className="absolute right-0 z-20 mt-1 min-w-40 origin-top-right animate-pop rounded-lg border border-line bg-surface p-1 shadow-xl shadow-black/20"
                    onClick={(event) => event.stopPropagation()}
                >
                    {children(() => close())}
                </div>
            )}
        </div>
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
            className={`flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-surface-2 focus:bg-surface-2 focus:outline-none ${danger ? 'text-danger' : 'text-fg'}`}
        >
            {icon && <Icon name={icon} className={hint ? 'self-start pt-0.5' : ''} />}
            {hint ? (
                <span className="min-w-0">
                    <span className="block">{children}</span>
                    <span className="block text-xs text-fg-subtle">{hint}</span>
                </span>
            ) : (
                children
            )}
        </button>
    );
}
