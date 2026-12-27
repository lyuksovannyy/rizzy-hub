import { useState } from 'react';
import type { MouseEvent } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';

import type { Line } from '@/lib/list';

import type { RowParts } from './cells';
import { useRowMenu } from './useRowMenu';

const parts: RowParts<string> = {
    columns: [],
    name: { id: 'name', label: 'Name', value: (row) => row },
    rowId: (row) => row,
    href: (row) => `/services/${row}`,
    actions: (row) => (row === 'bare' ? {} : { menu: [{ label: 'Stop' }] }),
    isOpen: () => false,
    wasToggled: () => false,
    onToggle: () => {},
};
const lines = (rows: string[]): Line<string>[] => rows.map((row, index) => ({ kind: 'row', row, index }));

let selected = '';
beforeEach(() => {
    selected = '';
    vi.stubGlobal('window', { getSelection: () => ({ toString: () => selected, containsNode: () => true }) });
});
afterEach(() => vi.unstubAllGlobals());

/** A right click on something in a row. `on` is what it hit, as one of the selectors the handler asks for. */
function click(row: string, { on, touch, ...keys }: Click = {}) {
    const element = { dataset: { row }, contains: () => true };
    const target = {
        closest: (selector: string) => {
            if (selector === '[data-row]') return element;
            return on && selector.split(', ').includes(on) ? {} : null;
        },
    };
    const event = {
        target,
        currentTarget: element,
        nativeEvent: { pointerType: touch ? 'touch' : 'mouse' },
        clientX: 3,
        clientY: 4,
        preventDefault: vi.fn(),
        ...keys,
    };
    return event as unknown as MouseEvent<HTMLElement> & { preventDefault: ReturnType<typeof vi.fn> };
}
type Click = { on?: string; touch?: boolean; shiftKey?: boolean };

/** The row whose menu is open after each step: the first gets the click, and each has the rows the list then holds. */
function openAfter(event: MouseEvent<HTMLElement>, ...steps: string[][]): (string | null)[] {
    const seen: (string | null)[] = [];
    function List() {
        const [step, setStep] = useState(0);
        const { marked, onContextMenu } = useRowMenu(parts, lines(steps[Math.max(step - 1, 0)]));
        // Without a browser, a step is a render that asks for the next one.
        if (step === 0) onContextMenu(event);
        else seen[step - 1] = marked;
        if (step < steps.length) setStep(step + 1);
        return null;
    }
    renderToStaticMarkup(<List />);
    return seen;
}

test('a right click opens the menu of its row in place of the browser’s', () => {
    const event = click('blog');
    expect(openAfter(event, ['wiki', 'blog'])).toEqual(['blog']);
    expect(event.preventDefault).toHaveBeenCalled();
});

test('the menu stays with its row while a poll replaces the rows around it', () => {
    expect(openAfter(click('blog'), ['blog'], ['new', 'blog'])).toEqual(['blog', 'blog']);
});

test('a menu whose row went away stays closed when the row returns', () => {
    expect(openAfter(click('blog'), ['blog', 'wiki'], ['wiki'], ['blog', 'wiki'])).toEqual(['blog', null, null]);
});

test('the browser keeps its menu where it has the better one', () => {
    const left: Click[] = [
        { shiftKey: true },
        { touch: true },
        ...['input', 'textarea', '[contenteditable]', 'pre', '.monaco-editor', '[data-row-details]'].map((on) => ({
            on,
        })),
    ];
    for (const how of left) {
        const event = click('blog', how);
        expect(openAfter(event, ['blog']), JSON.stringify(how)).toEqual([null]);
        expect(event.preventDefault).not.toHaveBeenCalled();
    }
    selected = 'some words';
    expect(openAfter(click('blog'), ['blog'])).toEqual([null]);
});

test('a row without actions keeps the browser’s menu', () => {
    const event = click('bare');
    expect(openAfter(event, ['bare'])).toEqual([null]);
    expect(event.preventDefault).not.toHaveBeenCalled();
});
