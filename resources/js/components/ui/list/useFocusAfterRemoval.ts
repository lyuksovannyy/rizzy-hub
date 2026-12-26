import { useEffect, useLayoutEffect, useRef } from 'react';
import type { RefObject } from 'react';

import { successor } from '@/lib/list';

const overlay = '[role=dialog], [role=alertdialog], [role=menu]';

const rowsIn = (root: HTMLElement) => [...root.querySelectorAll<HTMLElement>('[data-row]')];

/**
 * When the row holding the focus goes away, the browser drops the focus on the page. This hands it to
 * the row that took its place, else the one before, else the list, so a keyboard carries on from there.
 */
export function useFocusAfterRemoval(root: RefObject<HTMLElement | null>) {
    /** The row the focus was last in, until it moves elsewhere. */
    const held = useRef<string | null>(null);
    const order = useRef<string[]>([]);

    useEffect(() => {
        const list = root.current;
        if (!list) return;
        const enter = (event: FocusEvent) => {
            held.current = (event.target as HTMLElement).closest<HTMLElement>('[data-row]')?.dataset.row ?? null;
        };
        // A click on nothing takes the focus away on purpose; a removed row takes its element with it. A row's
        // menu and the question it asks lie outside the row, and a press there is still about that row.
        const press = (event: PointerEvent) => {
            if (!(event.target as HTMLElement).closest(`[data-row], ${overlay}`)) held.current = null;
        };
        list.addEventListener('focusin', enter);
        document.addEventListener('pointerdown', press);
        return () => {
            list.removeEventListener('focusin', enter);
            document.removeEventListener('pointerdown', press);
        };
    }, [root]);

    useLayoutEffect(() => {
        const list = root.current;
        if (!list) return;
        const rows = rowsIn(list);
        const before = order.current;
        order.current = rows.map((row) => row.dataset.row!);

        const lost = held.current;
        if (lost === null || order.current.includes(lost)) return;
        held.current = null;
        const heir = successor(lost, before, order.current);
        const until = performance.now() + 1000;
        const hand = () => {
            const active = document.activeElement;
            // The row can go before the question about it has closed, which then finds nothing to give the focus back to.
            if (active?.closest(overlay)) {
                if (performance.now() < until) requestAnimationFrame(hand);
                return;
            }
            if (active && active !== document.body) return;
            const row = rowsIn(list).find((candidate) => candidate.dataset.row === heir);
            const target =
                row?.querySelector<HTMLElement>('[data-slot=dropdown-menu-trigger]') ?? row?.querySelector('a');
            (target ?? list).focus();
        };
        hand();
    });
}
