import { useEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';

/** A small dropdown: closes on outside click, Escape, or after an item runs. */
export default function Menu({
    label,
    trigger,
    children,
}: {
    label: string;
    trigger?: ReactNode;
    children: (close: () => void) => ReactNode;
}) {
    const [open, setOpen] = useState(false);
    const root = useRef<HTMLDivElement>(null);

    useEffect(() => {
        if (!open) {
            return;
        }
        const onPointer = (event: PointerEvent) => {
            if (!root.current?.contains(event.target as Node)) {
                setOpen(false);
            }
        };
        const onKey = (event: KeyboardEvent) => event.key === 'Escape' && setOpen(false);
        document.addEventListener('pointerdown', onPointer);
        document.addEventListener('keydown', onKey);
        return () => {
            document.removeEventListener('pointerdown', onPointer);
            document.removeEventListener('keydown', onKey);
        };
    }, [open]);

    return (
        <div ref={root} className="relative">
            <button
                type="button"
                aria-label={label}
                aria-expanded={open}
                onClick={(event) => {
                    event.preventDefault();
                    event.stopPropagation();
                    setOpen((value) => !value);
                }}
                className={trigger ? 'btn-ghost' : 'rounded-md p-1.5 text-fg-muted hover:bg-surface-2 hover:text-fg'}
            >
                {trigger ?? <Icon name="more" />}
            </button>
            {open && (
                <div
                    role="menu"
                    className="absolute right-0 z-20 mt-1 min-w-40 origin-top-right animate-pop rounded-lg border border-line bg-surface p-1 shadow-xl shadow-black/20"
                    onClick={(event) => event.stopPropagation()}
                >
                    {children(() => setOpen(false))}
                </div>
            )}
        </div>
    );
}

export function MenuItem({
    icon,
    danger,
    onSelect,
    children,
}: {
    icon?: IconName;
    danger?: boolean;
    onSelect: () => void;
    children: ReactNode;
}) {
    return (
        <button
            type="button"
            role="menuitem"
            onClick={onSelect}
            className={`flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-surface-2 ${danger ? 'text-danger' : 'text-fg'}`}
        >
            {icon && <Icon name={icon} />}
            {children}
        </button>
    );
}
