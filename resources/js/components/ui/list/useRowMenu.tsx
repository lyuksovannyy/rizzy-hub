import { useState } from 'react';
import type { MouseEvent, ReactNode } from 'react';

import { ContextMenu } from '@/components/ui/Menu';
import { ActionItems, hasMenu, nameOf } from '@/components/ui/list/cells';
import type { RowParts } from '@/components/ui/list/cells';
import type { Line } from '@/lib/list';

/** Where a right click means the browser's own menu: text to copy, fields, editors, and what a row opened. */
const natives = 'input, textarea, select, [contenteditable], pre, .monaco-editor, .xterm, [data-row-details]';

/** Whether the reader selected text there, which the browser's menu copies. */
function selectedIn(element: HTMLElement): boolean {
    const selection = window.getSelection();
    return !!selection && selection.toString() !== '' && selection.containsNode(element, true);
}

/**
 * Right click, or the keyboard's menu key, on a row or card opens its actions there. One handler and one
 * menu for the whole list. Shift keeps the browser's menu.
 */
export function useRowMenu<T>(parts: RowParts<T>, lines: Line<T>[]) {
    // The row's id, not the row: a poll replaces the rows while the menu is open.
    const [opened, setOpened] = useState<{ id: string; at: { x: number; y: number }; link: string | null } | null>(
        null,
    );
    const placed = (id: string) =>
        lines.flatMap((line) => (line.kind === 'row' && parts.rowId(line.row) === id ? [line] : []))[0];
    const line = opened ? placed(opened.id) : undefined;
    const usable = opened && line && hasMenu(parts, line.row);
    // Closed for good: it must not open by itself, and take the keyboard, when a later poll brings the row back.
    if (opened && !usable) setOpened(null);

    const onContextMenu = (event: MouseEvent<HTMLElement>) => {
        const target = event.target as HTMLElement;
        const element = target.closest<HTMLElement>('[data-row]');
        // What a row shows in a portal, such as its open menu, is not in the list.
        if (!element || !event.currentTarget.contains(element) || event.defaultPrevented) return;
        // A finger held on a link means the phone's own menu; the row's stays behind its button.
        if (event.shiftKey || (event.nativeEvent as PointerEvent).pointerType === 'touch') return;
        const native = target.closest(natives);
        if ((native && element.contains(native)) || selectedIn(element)) return;

        const id = element.dataset.row!;
        const row = placed(id)?.row;
        if (!row || !hasMenu(parts, row)) return;
        event.preventDefault();
        // On a link to somewhere else, it is that link whose menu this takes the place of.
        const link = target.closest<HTMLAnchorElement>('a[href]')?.getAttribute('href') ?? parts.href?.(row) ?? null;
        setOpened({ id, at: { x: event.clientX, y: event.clientY }, link });
    };

    const menu: ReactNode = (
        <ContextMenu
            at={usable ? opened.at : null}
            onClose={() => setOpened(null)}
            label={line ? `Actions for ${nameOf(parts.name, line.row)}` : 'Actions'}
        >
            {usable && <ActionItems parts={parts} row={line.row} folded index={line.index} newTab={opened.link} />}
        </ContextMenu>
    );

    return { onContextMenu, menu, marked: usable ? opened.id : null };
}
