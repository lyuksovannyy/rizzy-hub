import { useEffect, useLayoutEffect, useRef } from 'react';
import type { RefObject } from 'react';

import { successor } from '@/lib/list';

const overlay = '[role=dialog], [role=alertdialog], [role=menu]';

/** Stands for the row while there is none. */
const EMPTY = '';

const rowsIn = (root: HTMLElement) => [...root.querySelectorAll<HTMLElement>('[data-row]')];

/**
 * When the row holding the focus goes away, the browser drops the focus on the page. This hands it to
 * the row that took its place, else the one before, else the list, so a keyboard carries on from there.
 * The button of an empty list goes with the first row, which then gets the focus.
 */
export function useFocusAfterRemoval(root: RefObject<HTMLElement | null>) {
    /** The row the focus was last in, until it moves elsewhere. */
    const held = useRef<string | null>(null);
    const order = useRef<string[]>([]);

    useEffect(() => {
        const list = root.current;
        if (!list) return;
        const enter = (event: FocusEvent) => {
            const row = (event.target as HTMLElement).closest<HTMLElement>('[data-row]');
            held.current = row?.dataset.row ?? (rowsIn(list).length === 0 ? EMPTY : null);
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
        if (lost === null || order.current.includes(lost) || (lost === EMPTY && rows.length === 0)) return;
        held.current = null;
        const heir = lost === EMPTY ? order.current[0] : successor(lost, before, order.current);
        const until = performance.now() + 1000;
        /** Frames in a row that the focus stood where it belongs, with nothing left that could move it. */
        let still = 0;
        // The row can go before the question about it has closed. The question then finds nothing to give the
        // focus back to and drops it on the page or on the list, even after it was handed on: so this waits
        // until the question is gone, and stops as soon as the reader has gone elsewhere.
        const hand = () => {
            const active = document.activeElement;
            const asking = !!active?.closest(overlay);
            const row = rowsIn(list).find((candidate) => candidate.dataset.row === heir);
            const target =
                row?.querySelector<HTMLElement>('[data-slot=dropdown-menu-trigger]') ?? row?.querySelector('a') ?? list;
            const dropped = !active || active === document.body || active === list;
            if (!asking && !dropped && active !== target) return;
            if (!asking && active !== target) target.focus();
            still = document.querySelector(overlay) ? 0 : still + 1;
            if (still < 3 && performance.now() < until) requestAnimationFrame(hand);
        };
        hand();
    });
}
