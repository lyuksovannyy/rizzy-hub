import { describe, expect, test } from 'vite-plus/test';

import {
    arrange,
    askedIn,
    arrangeServer,
    cleanFilter,
    describeFilter,
    filterRows,
    givingWay,
    initialQuery,
    isTyped,
    nextFit,
    nextSort,
    optionsFor,
    readPrefs,
    readQuery,
    receive,
    roomy,
    searchHint,
    sortRows,
    successor,
    writeQuery,
} from './list';
import type { Arranged, Field, Fit, Grouping, Query, Spec } from './list';

interface Host {
    name: string;
    reach: 'public' | 'lan' | 'internal';
    port: number | null;
    managed: boolean;
    tags: string[];
    created: string;
}

const host = (name: string, over: Partial<Host> = {}): Host => ({
    name,
    reach: 'public',
    port: 443,
    managed: false,
    tags: [],
    created: '2026-12-01T10:00:00Z',
    ...over,
});

const fields: Field<Host>[] = [
    { id: 'name', label: 'Name', value: (row) => row.name, searchable: true, sortable: true, filter: { kind: 'text' } },
    {
        id: 'reach',
        label: 'Reach',
        value: (row) => row.reach,
        searchable: (row) => (row.reach === 'public' ? 'Internet' : row.reach),
        sortable: true,
        filter: {
            kind: 'multi',
            options: [
                { value: 'public', label: 'Internet' },
                { value: 'lan', label: 'Local network' },
                { value: 'internal', label: 'Inside WireGuard' },
            ],
        },
    },
    { id: 'port', label: 'Port', value: (row) => row.port, sortable: true, filter: { kind: 'number' } },
    { id: 'managed', label: 'Kept by the hub', value: (row) => row.managed, filter: { kind: 'boolean' } },
    { id: 'tags', label: 'Tags', value: (row) => row.tags, searchable: true, filter: { kind: 'multi' } },
    { id: 'created', label: 'Created', value: (row) => row.created, sortable: true, filter: { kind: 'date' } },
];

const byReach: Grouping<Host> = {
    id: 'reach',
    label: 'Reach',
    key: (row) => row.reach,
    groups: [
        { key: 'public', label: 'Internet' },
        { key: 'lan', label: 'Local network' },
        { key: 'internal', label: 'Inside WireGuard', collapsed: true },
    ],
};

const spec: Spec<Host> = { fields, groupings: [byReach], initial: { group: 'reach' } };
const query = (over: Partial<Query> = {}): Query => ({ ...initialQuery(spec), group: null, ...over });
const names = (rows: Host[]) => rows.map((row) => row.name);
const many = (count: number, over: Partial<Host> = {}, prefix = 'h') =>
    Array.from({ length: count }, (_, i) => host(`${prefix}${i + 1}`, over));

/** The page as text: `# Label count` for a header, the row's name otherwise. */
const drawn = (page: Arranged<Host>) =>
    page.lines.map((line) =>
        line.kind === 'row'
            ? line.row.name
            : `# ${line.group.label} ${line.group.count}${line.continued ? ' (continued)' : ''}`,
    );

describe('filterRows', () => {
    const rows = [
        host('git.example.com', { tags: ['infra', 'code'] }),
        host('nas.lan', { reach: 'lan', port: 5000, tags: ['infra'] }),
        host('db.internal', { reach: 'internal', port: null, managed: true }),
        host('Резервное.рф', { created: '2026-12-24T09:00:00Z' }),
    ];
    const filter = (over: Partial<Query>) => names(filterRows(rows, fields, query(over)));

    test('search needs every word, in any searchable field, whatever its case or script', () => {
        expect(filter({ q: 'INFRA code' })).toEqual(['git.example.com']);
        expect(filter({ q: 'internet git' })).toEqual(['git.example.com']);
        expect(filter({ q: 'резервное' })).toEqual(['Резервное.рф']);
        expect(filter({ q: '5000' })).toEqual([]);
    });

    test('choices in one multi-select widen it, separate columns narrow each other', () => {
        expect(filter({ filters: { reach: ['lan', 'internal'] } })).toEqual(['nas.lan', 'db.internal']);
        expect(filter({ filters: { reach: ['lan', 'internal'], managed: true } })).toEqual(['db.internal']);
        expect(filter({ filters: { reach: ['lan'], managed: true } })).toEqual([]);
        expect(filter({ q: 'infra', filters: { reach: ['lan'] } })).toEqual(['nas.lan']);
    });

    test('a list value matches when any of its items does', () => {
        expect(filter({ filters: { tags: ['code'] } })).toEqual(['git.example.com']);
    });

    test('ranges include both ends and leave out rows without a value', () => {
        expect(filter({ filters: { port: { from: '443', to: '5000' } } })).not.toContain('db.internal');
        expect(filter({ filters: { port: { from: '444' } } })).toEqual(['nas.lan']);
        expect(filter({ filters: { created: { from: '2026-12-24', to: '2026-12-24' } } })).toEqual(['Резервное.рф']);
        expect(filter({ filters: { created: { to: '2026-12-23' } } })).toHaveLength(3);
    });

    test('false is a filter, not a missing one', () => {
        expect(filter({ filters: { managed: false } })).toHaveLength(3);
    });
});

describe('sorting', () => {
    test('is stable, numeric-aware, and keeps empty values last both ways', () => {
        const rows = [host('h10', { port: 1 }), host('h2', { port: null }), host('h1', { port: 1 })];
        expect(names(sortRows(rows, fields, [{ id: 'name', desc: false }]))).toEqual(['h1', 'h2', 'h10']);
        expect(names(sortRows(rows, fields, [{ id: 'port', desc: false }]))).toEqual(['h10', 'h1', 'h2']);
        expect(names(sortRows(rows, fields, [{ id: 'port', desc: true }]))).toEqual(['h10', 'h1', 'h2']);
        expect(
            names(
                sortRows(rows, fields, [
                    { id: 'port', desc: true },
                    { id: 'name', desc: false },
                ]),
            ),
        ).toEqual(['h1', 'h10', 'h2']);
        expect(names(rows)).toEqual(['h10', 'h2', 'h1']);
    });

    test('a header goes ascending, descending, off', () => {
        const up = nextSort([], 'name');
        const down = nextSort(up, 'name');
        expect([up, down, nextSort(down, 'name')]).toEqual([
            [{ id: 'name', desc: false }],
            [{ id: 'name', desc: true }],
            [],
        ]);
        expect(nextSort(up, 'port')).toEqual([{ id: 'port', desc: false }]);
        expect(nextSort(up, 'port', true)).toHaveLength(2);
        expect(nextSort(nextSort(up, 'port', true), 'name', true)[0]).toEqual({ id: 'name', desc: true });
    });
});

describe('arrange', () => {
    test('repeats a group header after a page break, with the total in both', () => {
        const rows = [...many(4, { reach: 'lan' }, 'lan'), ...many(12, {}, 'web')];
        const first = arrange(rows, spec, query({ group: 'reach', size: 10 }));
        const second = arrange(rows, spec, query({ group: 'reach', size: 10, page: 2 }));

        expect(drawn(first)[0]).toBe('# Internet 12');
        expect(first.lines).toHaveLength(11);
        expect(drawn(second)).toEqual([
            '# Internet 12 (continued)',
            'web11',
            'web12',
            '# Local network 4',
            'lan1',
            'lan2',
            'lan3',
            'lan4',
        ]);
    });

    test('a group that starts exactly on a page break is not a continued one', () => {
        const rows = [...many(10), ...many(2, { reach: 'lan' }, 'lan')];
        expect(drawn(arrange(rows, spec, query({ group: 'reach', size: 10 })))).toHaveLength(11);
        expect(drawn(arrange(rows, spec, query({ group: 'reach', size: 10, page: 2 })))).toEqual([
            '# Local network 2',
            'lan1',
            'lan2',
        ]);
    });

    test('folded groups count their members but take no room on pages', () => {
        const rows = [...many(3), ...many(30, { reach: 'internal' }, 'wg')];
        const folded = arrange(rows, spec, query({ group: 'reach', size: 10 }));
        expect(drawn(folded)).toEqual(['# Internet 3', 'h1', 'h2', 'h3', '# Inside WireGuard 30']);
        expect([folded.pages, folded.paged, folded.matched]).toEqual([1, 3, 33]);

        const open = arrange(rows, spec, query({ group: 'reach', size: 10 }), { internal: false });
        expect([open.pages, open.paged]).toEqual([4, 33]);
    });

    test('a group opened at the end of a full page opens there, and nothing is repeated on the next', () => {
        const rows = [...many(10), ...many(14, { reach: 'internal' }, 'wg')];
        const asked = query({ group: 'reach', size: 10 });
        const before = arrange(rows, spec, asked);
        expect([before.pages, before.groups[1].page]).toEqual([1, 1]);

        const first = arrange(rows, spec, asked, { internal: false }, ['internal']);
        expect([first.groups[1].page, first.lines.length, first.from, first.to]).toEqual([1, 22, 1, 20]);
        const second = arrange(rows, spec, { ...asked, page: 2 }, { internal: false }, ['internal']);
        expect(drawn(second)).toEqual(['# Inside WireGuard 14 (continued)', 'wg11', 'wg12', 'wg13', 'wg14']);
        expect([second.from, second.to, second.pages]).toEqual([21, 24, 2]);
    });

    test('a folded group stays with the row before it, whatever follows', () => {
        const rows = [...many(10), ...many(4, { reach: 'lan' }, 'lan'), ...many(3, { reach: 'internal' }, 'wg')];
        const asked = query({ group: 'reach', size: 10 });
        const folded = { lan: true, internal: false };
        expect(drawn(arrange(rows, spec, asked, folded)).at(-1)).toBe('# Local network 4');
        expect(drawn(arrange(rows, spec, { ...asked, page: 2 }, folded))[0]).toBe('# Inside WireGuard 3');
        expect(arrange(rows, spec, asked, { internal: false }, ['lan']).groups.map((group) => group.page)).toEqual([
            1, 1, 2,
        ]);
    });

    test('header counts follow the filters', () => {
        const rows = [host('git'), host('web'), host('nas', { reach: 'lan' })];
        expect(drawn(arrange(rows, spec, query({ group: 'reach', q: 'git' })))).toEqual(['# Internet 1', 'git']);
    });

    test('undeclared groups follow the declared ones, and keepEmpty survives until something is searched', () => {
        const grouping: Grouping<Host> = {
            id: 'first',
            label: 'First letter',
            key: (row) => row.name[0],
            groups: [
                { key: 'z', label: 'Z' },
                { key: 'x', label: 'Broken', keepEmpty: true },
            ],
            format: (key) => key.toUpperCase(),
        };
        const custom = { fields, groupings: [grouping] };
        const rows = [host('b'), host('a'), host('z')];
        expect(drawn(arrange(rows, custom, query({ group: 'first' })))).toEqual([
            '# Z 1',
            'z',
            '# Broken 0',
            '# A 1',
            'a',
            '# B 1',
            'b',
        ]);
        expect(drawn(arrange(rows, custom, query({ group: 'first', q: 'a' })))).toEqual(['# A 1', 'a']);
    });

    test('moves back to the last page when rows were deleted', () => {
        const page = arrange(many(20), spec, query({ size: 10, page: 3 }));
        expect([page.page, page.pages, page.lines.length]).toEqual([2, 2, 10]);
        expect(arrange([], spec, query({ page: 5 })).page).toBe(1);
    });

    test('order mode keeps the given order and reports each row its real place', () => {
        const rows = [host('c'), host('a'), host('b', { reach: 'lan' })];
        const ordered: Spec<Host> = { ...spec, order: true };
        const asked = query({ group: 'reach', sort: [{ id: 'name', desc: false }] });
        expect(drawn(arrange(rows, ordered, asked))).toEqual(['c', 'a', 'b']);
        expect(arrange(rows, ordered, { ...asked, q: 'b' }).lines).toMatchObject([{ index: 2 }]);
        expect(initialQuery(ordered)).toMatchObject({ sort: [], group: null });
    });
});

test('arrangeServer trusts the totals it is given', () => {
    const answer = {
        rows: [host('w11'), host('n1', { reach: 'lan' })],
        total: 40,
        groups: [
            { key: 'public', count: 11 },
            { key: 'lan', count: 29 },
        ],
    };
    const page = arrangeServer(answer, spec, query({ group: 'reach', size: 10, page: 2 }));
    expect(drawn(page)).toEqual(['# Internet 11 (continued)', 'w11', '# Local network 29', 'n1']);
    expect([page.page, page.pages, page.matched]).toEqual([2, 4, 40]);
    expect(drawn(arrangeServer(answer, spec, query({ group: 'reach', size: 10, page: 2 }), { public: true }))).toEqual([
        '# Internet 11 (continued)',
        '# Local network 29',
        'n1',
    ]);
});

describe('the query in a URL', () => {
    const write = (over: Partial<Query>, given: Spec<Host> = spec, start = '') => {
        const params = new URLSearchParams(start);
        writeQuery(params, 'hosts', given, { ...initialQuery(given), ...over });
        return params;
    };

    test('survives a round trip', () => {
        const full: Query = {
            q: 'a & b',
            filters: {
                name: 'x..y',
                reach: ['lan', 'public'],
                tags: ['a,b', '50%', '%2C'],
                managed: false,
                port: { from: '80' },
                created: { from: '2026-12-01', to: '2026-12-24' },
            },
            sort: [
                { id: 'created', desc: true },
                { id: 'name', desc: false },
            ],
            group: null,
            page: 3,
            size: 25,
        };
        const text = write(full).toString();
        expect(readQuery(new URLSearchParams(text), 'hosts', spec)).toEqual(full);
    });

    test('leaves defaults out, other parameters alone and other lists apart', () => {
        expect(write({}, spec, 'tab=domains&hosts.q=old&zones.q=keep').toString()).toBe('tab=domains&zones.q=keep');
        expect(write({ group: null }).toString()).toBe('hosts.group=none');
        const params = new URLSearchParams('zones.q=other');
        expect(readQuery(params, 'hosts', spec).q).toBe('');
    });

    test('ignores what the list does not know', () => {
        const params = new URLSearchParams(
            'hosts.f.reach=&hosts.f.gone=1&hosts.f.port=a..b&hosts.f.created=2026-02-31..&hosts.f.managed=maybe' +
                '&hosts.sort=tags,nope&hosts.group=nope&hosts.page=-4&hosts.size=9999',
        );
        expect(readQuery(params, 'hosts', spec)).toEqual(initialQuery(spec));
    });

    test('carries the page size only when the server pages', () => {
        const server = { ...spec, server: true };
        expect(write({ size: 50 }).toString()).toBe('');
        expect(readQuery(write({ size: 50 }, server), 'hosts', server).size).toBe(50);
    });
});

describe('answers to a server list', () => {
    const server = { ...spec, server: true };
    const isAsked = (query: string) => {
        const asked = askedIn(new URLSearchParams(query), 'd', server);
        return (params: URLSearchParams) => askedIn(params, 'd', server) === asked;
    };
    const [first, second] = [{ rows: ['page 1'] }, { rows: ['page 2'] }];

    test('a poll that left before the page changed keeps its rows to itself', () => {
        const onSecond = isAsked('d.page=2');
        const answer = { url: '/things?d.page=2', props: { d: second, status: 'running' } };
        expect(receive(answer, { d: first, status: 'running' }, ['d'], onSecond)).toBe('current');
        expect(answer.props.d).toBe(second);

        const late = { url: '/things', props: { d: first, status: 'stopped' } };
        expect(receive(late, { d: second, status: 'running' }, ['d.rows', 'd.total'], onSecond)).toBe('stale');
        expect(late.props).toEqual({ d: second, status: 'stopped' });
    });

    test('an answer without the list says nothing about it', () => {
        const answer = { url: '/things', props: { d: second, status: 'stopped' } };
        expect(receive(answer, { d: second, status: 'running' }, ['d'], isAsked('d.page=2'))).toBe('nothing');
    });

    test('another spelling, order or list in the URL is the same question', () => {
        const asked = isAsked('d.q=a&d.f.reach=lan&d.page=1');
        expect(asked(new URLSearchParams('zones.page=4&d.f.reach=lan&d.q=a&tab=x'))).toBe(true);
        expect(asked(new URLSearchParams('d.f.reach=lan'))).toBe(false);
    });
});

test('only filters that are typed into wait for more', () => {
    const typed = (after: Query['filters']) => isTyped(fields, { reach: ['lan'], name: 'x' }, after);
    expect(typed({ reach: ['lan'], name: 'xy' })).toBe(true);
    expect(typed({ reach: ['lan'], name: 'x', port: { from: '8' } })).toBe(true);
    expect(typed({ reach: ['lan', 'public'], name: 'x' })).toBe(false);
    expect(typed({ reach: ['lan'], name: 'x', managed: true })).toBe(false);
});

describe('stored preferences', () => {
    const known = { columns: ['name', 'port'], views: ['table', 'cards'], groupings: ['reach'] };
    const none = { columns: {}, size: null, view: null, collapsed: {} };

    test('damaged or outdated storage falls back piece by piece', () => {
        for (const raw of [null, '', '{', 'null', '[]', '7', '{"columns":[],"collapsed":3,"view":1,"size":"x"}']) {
            expect(readPrefs(raw, null, known)).toEqual(none);
        }
        const raw = JSON.stringify({
            columns: { port: false, gone: true, name: 'yes' },
            size: 7,
            view: 'cards',
            collapsed: { reach: { lan: true, x: 1 }, gone: { a: true } },
        });
        expect(readPrefs(raw, null, known)).toEqual({
            columns: { port: false },
            size: null,
            view: 'cards',
            collapsed: { reach: { lan: true } },
        });
    });

    test('honours the page size usePagination stored', () => {
        expect(readPrefs(null, '50', known).size).toBe(50);
        expect(readPrefs('{"size":10}', '50', known).size).toBe(10);
        expect(readPrefs(null, '33', known).size).toBeNull();
    });
});

test('options keep their declared order, count rows and pick up values nobody declared', () => {
    const rows = [host('a', { tags: ['x', 'b'] }), host('b', { reach: 'lan', tags: ['b'] })];
    expect(optionsFor(rows, fields[1]).map((option) => [option.label, option.count])).toEqual([
        ['Internet', 1],
        ['Local network', 1],
        ['Inside WireGuard', 0],
    ]);
    expect(optionsFor(rows, fields[4]).map((option) => [option.value, option.count])).toEqual([
        ['b', 2],
        ['x', 1],
    ]);
});

test('every choice offered can be made, declared or not', () => {
    const rows = [host('a', { reach: 'offline' as Host['reach'] }), host('b')];
    const choices = optionsFor(rows, fields[1], ['gone']).map((option) => option.value);
    expect(choices).toEqual(['public', 'lan', 'internal', 'gone', 'offline']);

    const chosen = readQuery(new URLSearchParams('hosts.f.reach=offline'), 'hosts', spec);
    expect(chosen.filters).toEqual({ reach: ['offline'] });
    expect(names(filterRows(rows, fields, chosen))).toEqual(['a']);
    for (const value of choices) expect(cleanFilter(fields[1].filter!, [value])).toEqual([value]);
});

test('filters are described in the words the page uses', () => {
    expect(describeFilter(fields[1].filter!, ['public', 'lan'])).toBe('Internet, Local network');
    expect(describeFilter({ kind: 'boolean', yes: 'By the hub' }, true)).toBe('By the hub');
    expect(describeFilter({ kind: 'number', unit: 'MB' }, { from: '5' })).toBe('from 5 MB');
    expect(cleanFilter({ kind: 'multi' }, [])).toBeNull();
});

test('groups declared keepEmpty keep their header without a single row, in both sources', () => {
    const grouping: Grouping<Host> = {
        id: 'account',
        label: 'Account',
        key: (row) => row.name[0],
        groups: [
            { key: 'a', label: 'First' },
            { key: 'b', label: 'Broken', keepEmpty: true },
            { key: 'c', label: 'Last' },
        ],
    };
    const custom = { fields, groupings: [grouping] };
    const asked = query({ group: 'account', size: 10 });
    expect(drawn(arrange([], custom, asked))).toEqual(['# Broken 0']);
    expect(drawn(arrangeServer({ rows: [], total: 0 }, custom, asked))).toEqual(['# Broken 0']);
    expect(drawn(arrangeServer({ rows: [host('c'), host('d')], total: 2 }, custom, asked))).toEqual([
        '# Broken 0',
        '# Last 1',
        'c',
        '# d 1',
        'd',
    ]);
    const groups = [
        { key: 'a', count: 10 },
        { key: 'x', label: 'Unread', count: 0 },
        { key: 'c', count: 1 },
    ];
    const second = arrangeServer({ rows: [host('c')], total: 11, groups }, custom, { ...asked, page: 2 });
    expect(drawn(second)).toEqual(['# Last 1', 'c']);
    expect(drawn(arrangeServer({ rows: [], total: 0, groups: [groups[1]] }, custom, { ...asked, q: 'z' }))).toEqual([]);
});

test("columns that do not fit leave from the least important, and the reader's own choice last", () => {
    const columns = [
        { id: 'name', visibility: 'required' },
        { id: 'status', mobile: 'secondary' as const },
        { id: 'used' },
        { id: 'note', mobile: 'hidden' as const },
        { id: 'accounts' },
        { id: 'issuer', visibility: 'optIn' },
    ];
    const ids = (chosen: Record<string, boolean>) => givingWay(columns, chosen).map((column) => column.id);
    expect(ids({})).toEqual(['note', 'issuer', 'accounts', 'used', 'status']);
    expect(ids({ issuer: true })).toEqual(['note', 'accounts', 'used', 'status', 'issuer']);
});

/** A table whose columns and actions are this wide, fitted until it settles, as `useColumnFit` does. */
function fitted(from: Fit, room: number, widths: Record<string, number>, spare: string[], inUse: string[] = []): Fit {
    let fit = from;
    for (let step = 0; step < 50; step++) {
        const drawn = Object.keys(widths).filter((id) => !fit.tucked.includes(id));
        const needed = fit.crowded
            ? null
            : Math.max(
                  room,
                  drawn.reduce((sum, id) => sum + widths[id], 0),
              );
        const next = nextFit(fit, { room, needed, spare, inUse });
        if (next === fit) return fit;
        fit = next;
    }
    throw new Error('it never settles');
}

const widths = { name: 300, kind: 100, note: 200, count: 100 };
const spare = ['count', 'note', 'kind'];

test('a table gives up its least columns and takes them back when there is room', () => {
    expect(fitted(roomy, 700, widths, spare)).toBe(roomy);
    const narrow = fitted(roomy, 450, widths, spare);
    expect(narrow).toMatchObject({ wrap: 4, tucked: ['count', 'note'] });
    expect(fitted(narrow, 599, widths, spare).tucked).toEqual(['count', 'note']);
    expect(fitted(narrow, 600, widths, spare).tucked).toEqual(['count']);
    expect(fitted(narrow, 700, widths, spare)).toEqual(roomy);
});

test('text wraps early before any column leaves', () => {
    const wide = { room: 700, needed: 800, spare, inUse: [''] };
    const early = nextFit(roomy, wide);
    expect(early).toMatchObject({ wrap: 1, tucked: [] });
    expect(nextFit(early, { ...wide, needed: 700 })).toBe(early);
    expect(nextFit(early, { ...wide, room: 800, needed: 700 })).toEqual(roomy);
});

test('the search box names what it looks through', () => {
    const value = () => '';
    const field = (label: string, over: Partial<Field<Host>> = {}) => ({
        id: label,
        label,
        value,
        searchable: true,
        ...over,
    });
    expect(searchHint([field('Host'), field('Port', { searchable: false }), field('DNS name')])).toBe(
        'Search host or DNS name',
    );
    expect(searchHint([field('Service'), field('Result', { searchLabel: 'error' }), field('Commit')])).toBe(
        'Search service, error or commit',
    );
    expect(searchHint([field('Zone')])).toBe('Search zone');
    expect(searchHint(['Name', 'Image', 'Server', 'Ports', 'ID'].map((label) => field(label)))).toBe(
        'Search name, image, server, ports and more',
    );
});

test('rows that get narrower do not bring a column back by themselves, starting over does', () => {
    const long = fitted(roomy, 700, { ...widths, note: 900 }, spare);
    expect(long.tucked).toEqual(['count', 'note']);
    expect(fitted(long, 700, widths, spare).tucked).toEqual(['count', 'note']);
    expect(fitted(roomy, 700, widths, spare).tucked).toEqual([]);
});

test('a table without room for its required columns is no table until there is', () => {
    const crowded = fitted(roomy, 250, widths, spare);
    expect(crowded).toMatchObject({ tucked: spare, crowded: true });
    expect(fitted(crowded, 299, widths, spare).crowded).toBe(true);
    expect(fitted(crowded, 300, widths, spare)).toMatchObject({ tucked: spare, crowded: false });
});

test('a column in use stays while the others make room, and leaves once it is not', () => {
    const typing = fitted(roomy, 450, widths, spare, ['count']);
    expect(typing.tucked).toEqual(['note', 'kind']);
    const tight = fitted(roomy, 350, widths, spare, ['count']);
    expect(tight).toMatchObject({ tucked: ['note', 'kind'], crowded: false });
    expect(fitted(tight, 350, widths, spare).tucked).toEqual(['note', 'kind', 'count']);
    expect(fitted(roomy, 250, widths, spare, ['']).crowded).toBe(false);
});

test('a removed row hands the focus to the next row that is left, else to the one before', () => {
    const before = ['a', 'b', 'c', 'd'];
    expect(successor('b', before, ['a', 'c', 'd'])).toBe('c');
    expect(successor('b', before, ['a', 'd'])).toBe('d');
    expect(successor('d', before, ['a', 'b', 'c'])).toBe('c');
    expect(successor('a', before, [])).toBeUndefined();
});
