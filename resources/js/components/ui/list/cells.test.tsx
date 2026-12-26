import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import TableView from './TableView';
import { ActionCell, nameOf } from './cells';
import type { RowParts } from './cells';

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
