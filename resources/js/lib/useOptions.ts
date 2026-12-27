import { useEffect, useId, useRef, useState } from 'react';
import type { KeyboardEvent, MouseEvent, PointerEvent } from 'react';

/** The option an arrow key leads to. It wraps around, and from none it starts at the near end. */
export function nextOption(active: number, key: string, count: number): number {
    if (count === 0) return -1;
    if (key === 'ArrowDown') return (active + 1) % count;
    return active <= 0 ? count - 1 : active - 1;
}

/** What a key in the field does to its list; `null` leaves the key to the field. */
export function answerKey(
    key: string,
    { active, count, isDisabled }: { active: number; count: number; isDisabled?: (index: number) => boolean },
): { move: number } | { pick: number } | 'nothing' | null {
    if (count === 0) return null;
    if (key === 'ArrowDown' || key === 'ArrowUp') return { move: nextOption(active, key, count) };
    if (key !== 'Enter' || active < 0) return null;
    return isDisabled?.(active) ? 'nothing' : { pick: active };
}

/**
 * A list of options worked from the field above it, which keeps the focus: arrow keys, Enter and the
 * pointer. `count` is 0 while the list is closed. `ui/OptionList` draws it.
 */
export function useOptions({
    count,
    onPick,
    isDisabled,
    initial = -1,
}: {
    count: number;
    onPick: (index: number) => void;
    /** Such an option can be highlighted, so its reason is read, but not picked. */
    isDisabled?: (index: number) => boolean;
    /** What is highlighted at first; -1 is nothing. */
    initial?: number;
}) {
    const id = useId();
    const [chosen, setChosen] = useState(initial);
    /** The list doesn't scroll under a pointer that is on it. */
    const pointed = useRef(false);
    // The list may have become shorter since.
    const active = Math.min(chosen, count - 1);
    const optionId = (index: number) => `${id}-${index}`;

    useEffect(() => {
        if (active >= 0 && !pointed.current) {
            document.getElementById(`${id}-${active}`)?.scrollIntoView({ block: 'nearest' });
        }
    }, [id, active]);

    const setActive = (index: number) => {
        pointed.current = false;
        setChosen(index);
    };

    return {
        active,
        setActive,
        inputProps: {
            role: 'combobox' as const,
            'aria-autocomplete': 'list' as const,
            'aria-expanded': count > 0,
            'aria-controls': id,
            'aria-activedescendant': active >= 0 ? optionId(active) : undefined,
            autoComplete: 'off',
            onKeyDown: (event: KeyboardEvent<HTMLInputElement>) => {
                if (event.nativeEvent.isComposing) return;
                const answer = answerKey(event.key, { active, count, isDisabled });
                if (!answer) return;
                event.preventDefault();
                if (answer === 'nothing') return;
                if ('move' in answer) setActive(answer.move);
                else onPick(answer.pick);
            },
        },
        listProps: { id, role: 'listbox' as const },
        optionProps: (index: number) => ({
            id: optionId(index),
            role: 'option' as const,
            'aria-selected': index === active,
            'aria-disabled': isDisabled?.(index) || undefined,
            // The field keeps the focus.
            onMouseDown: (event: MouseEvent) => event.preventDefault(),
            onPointerMove: (event: PointerEvent) => {
                // A list that scrolls under a resting pointer reports a move too.
                if (index === active || (event.movementX === 0 && event.movementY === 0)) return;
                pointed.current = true;
                setChosen(index);
            },
            onClick: () => {
                if (!isDisabled?.(index)) onPick(index);
            },
        }),
    };
}

export type OptionParts = ReturnType<typeof useOptions>;
