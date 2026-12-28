import { Popover as PopoverPrimitive } from '@base-ui/react/popover';
import { useEffect, useRef, useState } from 'react';
import type { InputHTMLAttributes, ReactNode, RefObject } from 'react';

import Icon from '@/components/ui/Icon';
import OptionList from '@/components/ui/OptionList';
import type { Option } from '@/components/ui/OptionList';
import { turn } from '@/components/ui/turn';
import { answersItself } from '@/lib/fieldErrors';
import { useOptions } from '@/lib/useOptions';
import { cn } from '@/lib/utils';

/**
 * A press beside a dialog is how the dialog is dismissed. While a list is open in it, that press is
 * meant for the list, so the click that follows doesn't reach the dialog.
 */
function keepDialog(field: HTMLElement | null, press: PointerEvent) {
    const dialog = field?.closest('[role="dialog"], [role="alertdialog"]');
    const pressed = press.target;
    if (!dialog || !(pressed instanceof Element)) return;
    if (!pressed.contains(dialog) && !pressed.matches('[data-slot="dialog-overlay"]')) return;

    const over = new AbortController();
    const { signal } = over;
    window.addEventListener(
        'click',
        (click) => {
            click.stopPropagation();
            over.abort();
        },
        { capture: true, signal },
    );
    // A press that ended without a click leaves nothing behind. This one is still on its way down.
    setTimeout(() => {
        for (const next of ['pointerdown', 'keydown']) {
            window.addEventListener(next, () => over.abort(), { capture: true, signal });
        }
    });
}

/**
 * The list under a field that keeps the focus. It floats, so it doesn't push the form around, and it
 * closes before the dialog it is in. One that is cut off fades at its end, so the rest is not missed.
 */
export function Suggestions({
    box,
    open,
    onClose,
    className,
    children,
}: {
    /** The field with everything in its frame: as wide as the list, and it answers its own presses. */
    box: RefObject<HTMLElement | null>;
    open: boolean;
    onClose: () => void;
    className?: string;
    children: ReactNode;
}) {
    useEffect(() => {
        if (!open) return;
        const pressed = (event: PointerEvent) => keepDialog(box.current, event);
        window.addEventListener('pointerdown', pressed, true);
        return () => window.removeEventListener('pointerdown', pressed, true);
    }, [open, box]);

    return (
        <PopoverPrimitive.Root
            open={open}
            onOpenChange={(next, { event }) => {
                if (!next && !(event.target instanceof Node && box.current?.contains(event.target))) onClose();
            }}
        >
            <PopoverPrimitive.Portal>
                <PopoverPrimitive.Positioner
                    anchor={box}
                    className="z-50 outline-none"
                    align="start"
                    sideOffset={4}
                    collisionPadding={8}
                >
                    <PopoverPrimitive.Popup
                        data-slot="autocomplete-list"
                        // The field keeps the focus, and the list in it says what it is.
                        role="presentation"
                        initialFocus={false}
                        finalFocus={false}
                        onMouseDown={(event) => event.preventDefault()}
                        className="popover w-(--anchor-width) origin-(--transform-origin) overflow-clip rounded-[calc(var(--radius)*1.75)] outline-none transition-[opacity,scale] duration-(--motion-fast) ease-out-soft data-ending-style:scale-95 data-ending-style:opacity-0 data-ending-style:duration-(--motion-exit) data-starting-style:scale-95 data-starting-style:opacity-0"
                    >
                        <div
                            className={cn(
                                'scroll-tail max-h-[min(26rem,calc(var(--available-height)-2px))] overflow-y-auto overscroll-contain p-1.5',
                                className,
                            )}
                        >
                            {children}
                        </div>
                    </PopoverPrimitive.Popup>
                </PopoverPrimitive.Positioner>
            </PopoverPrimitive.Portal>
        </PopoverPrimitive.Root>
    );
}

/**
 * A field that holds a value of its own and suggests some under it, worked like every option list
 * (`useOptions`). Typing, a click, the arrow keys and the button at its end open it; focus alone doesn't.
 */
export function Autocomplete({
    value,
    onChange,
    options,
    groups,
    listLabel,
    empty,
    notice,
    toggle = true,
    onOpenChange,
    className,
    ...input
}: Omit<InputHTMLAttributes<HTMLInputElement>, 'value' | 'onChange' | 'list'> & {
    value: string;
    /** Typed, or the `key` of the option that was picked. */
    onChange: (value: string) => void;
    options: Option[];
    /** Headings, in order, each over the next `count` options. */
    groups?: { label: string; count: number }[];
    /** What the list holds, for screen readers. */
    listLabel: string;
    /** Shown in the list while there is nothing to offer; without it there is no list then. */
    empty?: ReactNode;
    /** Shown over the options. The list covers what stands under the field, so say it in both places. */
    notice?: ReactNode;
    /** The button at the end; leave it out where there is never anything to offer. */
    toggle?: boolean;
    /** Asked to open or close, by any way; typing asks before it calls `onChange`. */
    onOpenChange?: (open: boolean) => void;
}) {
    const box = useRef<HTMLDivElement>(null);
    const field = useRef<HTMLInputElement>(null);
    const [open, setOpen] = useState(false);
    const shown = open && (options.length > 0 || Boolean(empty));

    const show = (next: boolean) => {
        setOpen(next);
        onOpenChange?.(next);
        if (!next) parts.setActive(-1);
    };
    const parts = useOptions({
        count: shown ? options.length : 0,
        isDisabled: (index) => Boolean(options[index]?.disabled),
        onPick: (index) => {
            onChange(options[index].key);
            show(false);
        },
    });

    return (
        <div ref={box} className={cn('relative', className)}>
            <input
                autoCapitalize="none"
                spellCheck={false}
                {...input}
                {...parts.inputProps}
                ref={(element) => {
                    field.current = element;
                    answersItself(element);
                }}
                className="input pr-10"
                value={value}
                onClick={() => show(true)}
                onBlur={(event) => {
                    show(false);
                    input.onBlur?.(event);
                }}
                onChange={(event) => {
                    parts.setActive(-1);
                    show(true);
                    onChange(event.target.value);
                }}
                onKeyDown={(event) => {
                    if (!shown && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
                        event.preventDefault();
                        show(true);
                    } else if (event.key === 'Escape' && shown) {
                        // Closes the list, not the dialog around it.
                        event.preventDefault();
                        event.stopPropagation();
                        show(false);
                    } else {
                        // Closed only by the blur, the list would take the focus down with it.
                        if (event.key === 'Tab') show(false);
                        parts.inputProps.onKeyDown(event);
                    }
                }}
            />
            {toggle && (
                <button
                    type="button"
                    // The arrow keys do the same from the field.
                    tabIndex={-1}
                    aria-label={shown ? 'Close the list' : 'Open the list'}
                    className="tap absolute inset-y-0 right-0 w-9 justify-center text-fg-muted hover:text-fg"
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => {
                        field.current?.focus();
                        show(!shown);
                    }}
                >
                    <Icon name="chevron" size={16} className={cn(turn, shown && 'rotate-180')} />
                </button>
            )}
            <Suggestions box={box} open={shown} onClose={() => show(false)}>
                {notice && (
                    // Over the field the list covers nothing. Screen readers hear it from under the field.
                    <p
                        aria-hidden
                        className="mb-1 border-b border-line px-2.5 pt-1 pb-2 text-xs wrap-anywhere text-fg in-data-[side=top]:hidden"
                    >
                        {notice}
                    </p>
                )}
                <OptionList
                    options={options}
                    parts={parts}
                    label={listLabel}
                    groups={groups?.filter(({ count }) => count > 0)}
                    empty={empty}
                />
            </Suggestions>
        </div>
    );
}
