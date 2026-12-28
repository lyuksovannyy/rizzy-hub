import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import { DropdownMenu } from '@/components/ui/base/dropdown-menu';

import ColumnsMenu from './ColumnsMenu';
import GroupHeader from './GroupHeader';
import TableView from './TableView';
import { ActionCell, ActionItems, Cell, nameOf } from './cells';
import type { RowParts } from './cells';
import type { View } from './types';

const name = { id: 'name', label: 'Zone', value: (row: string) => row, filter: { kind: 'text' as const } };
const parts: RowParts<string> = {
    columns: [name],
    name,
    rowId: (row) => row,
    actions: () => ({ primary: { label: 'Show hosts', href: '/hosts' } }),
    isOpen: () => false,
    wasToggled: () => false,
    onToggle: () => {},
};

test("a row's visible link says which row it is about", () => {
    const link = renderToStaticMarkup(<ActionCell parts={parts} row="example.com" />);
    expect(link).toMatch(/<a [^>]*aria-label="Show hosts: example.com"/);
    expect(link).not.toContain('type=');
});

test('a heading is named by its column alone, and its filter by itself', () => {
    const table = renderToStaticMarkup(
        <TableView
            label="Zones"
            lines={[]}
            parts={parts}
            sort={[]}
            onSort={() => {}}
            filtering={{ rows: [], counted: true, filters: {}, onChange: () => {} }}
            onFold={() => {}}
            fades={() => false}
        />,
    );
    expect(table).toMatch(/<th [^>]*aria-label="Zone"/);
    expect(table).toMatch(/<button [^>]*aria-label="Filter by Zone"/);
});

test('a row named by its date is not read out as an ISO string', () => {
    const made = { id: 'created', label: 'Made', value: (row: string) => row, filter: { kind: 'date' as const } };
    expect(nameOf(made, '2026-12-26T10:00:00Z')).toMatch(/2026/);
    expect(nameOf(made, '2026-12-26T10:00:00Z')).not.toContain('T10');
});

test('a row can say in words what tells it apart', () => {
    expect(nameOf({ ...name, name: (row: string) => `${row}, by hand` }, 'Today')).toBe('Today, by hand');
});

test('a date is shown as people read it, with or without a filter', () => {
    const at = '2026-11-05T14:30:38.439Z';
    const plain = { id: 'sent', label: 'Last message', value: (row: string) => row };
    for (const column of [plain, { ...plain, filter: { kind: 'date' as const } }]) {
        const text = renderToStaticMarkup(<Cell column={column} row={at} />);
        expect(text).toMatch(/^<time /);
        expect(text.replace(/<[^>]*>/g, '')).not.toContain('2026-11');
    }
});

/** The labels of a menu's lines in order, `|` for a hairline, `(…)` around what can't be used. */
function menuOf(given: Partial<RowParts<string>>, props: { folded?: boolean; index?: number; newTab?: string } = {}) {
    const html = renderToStaticMarkup(
        <DropdownMenu open>
            <ActionItems parts={{ ...parts, ...given }} row="blog" {...props} />
        </DropdownMenu>,
    );
    const items = html.match(/<(a|div) [^>]*data-slot="dropdown-menu-[^"]*"[^>]*>.*?(?=<(?:a|div) [^>]*data-slot=|$)/g);
    return (items ?? []).map((item) => {
        if (item.includes('dropdown-menu-separator')) return '|';
        const text = item.replace('<span class="block text-xs', ': $&').replace(/<[^>]*>/g, '');
        return item.includes('aria-disabled="true"') ? `(${text})` : text;
    });
}
const some = {
    actions: () => ({
        primary: { label: 'Open', href: 'https://blog.example.com', external: true },
        menu: [{ label: 'Remove', danger: true, confirm: 'Remove blog?' }, false as const, { label: 'Edit' }],
    }),
};

test('a menu puts what destroys last, and the primary action first where it has no button', () => {
    expect(menuOf(some)).toEqual(['Edit', '|', 'Remove']);
    expect(menuOf(some, { folded: true })).toEqual(['Open', 'Edit', '|', 'Remove']);
});

test('"Open in new tab" leads the menu at the pointer, and only for a link', () => {
    expect(menuOf(some, { folded: true, newTab: '/services/1' })).toEqual([
        'Open in new tab',
        '|',
        'Open',
        'Edit',
        '|',
        'Remove',
    ]);
    // The button's own menu, for a row that has a page all the same.
    expect(menuOf({ ...some, href: () => '/services/1' }, { folded: true })).not.toContain('Open in new tab');
});

test('an action that is unavailable says why, and all of them wait for one that is running', () => {
    const kept = { actions: () => ({ menu: [{ label: 'Edit' }, { label: 'Remove', reason: 'Kept by the hub.' }] }) };
    expect(menuOf(kept)).toEqual(['Edit', '(Remove: Kept by the hub.)']);
    expect(menuOf({ ...kept, pending: () => 'removing' })).toEqual(['(Edit: Removing)', '(Remove: Removing)']);
});

test('an ordered list moves its rows from the same menu', () => {
    const order = { total: 2, onMove: () => {}, blocked: false };
    expect(menuOf({ actions: undefined, order }, { index: 0 })).toEqual(['(Move up: Already the first)', 'Move down']);
});

test('a column says in which form its dates are told', () => {
    const made = { id: 'made', label: 'Made', value: (row: string) => row, time: 'full' as const };
    const html = renderToStaticMarkup(<Cell column={made} row="2020-11-05T14:30:38Z" />);
    expect(html).toMatch(/^<time [^>]*title="\d+ years ago"[^>]*>5 Nov 2020, /);
});

test('a day over a group is a date like every other', () => {
    const header = (key: string) =>
        renderToStaticMarkup(
            <GroupHeader
                group={{ key, label: 'A label', count: 2, collapsed: false, page: 1 }}
                continued={false}
                onFold={() => {}}
            />,
        );
    expect(header('2026-12-24')).toMatch(/<time dateTime="2026-12-24" title="[^"]*"[^>]*>Thu, 24 Dec 2026</);
    expect(header('docker')).toContain('A label');
});

test('a list that can be a grid calls its menu View, whatever else is in it', () => {
    const choice = {
        columns: [name],
        isShown: () => true,
        repeated: () => false,
        tucked: () => false,
        onShow: () => {},
        customised: false,
        onReset: () => {},
        onView: () => {},
        pickable: true,
    };
    const menu = (part: { views: View[]; view: View; fixed: boolean }) =>
        renderToStaticMarkup(<ColumnsMenu {...choice} {...part} />);
    const views: View[] = ['cards', 'table'];
    expect(menu({ views, view: 'cards', fixed: true })).toMatch(/aria-label="View"/);
    expect(menu({ views, view: 'table', fixed: false })).toMatch(/aria-label="View and columns"/);
    expect(menu({ views: ['table'], view: 'table', fixed: false })).toMatch(/aria-label="Columns"/);
});
