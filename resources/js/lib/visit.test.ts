import { expect, test } from 'vite-plus/test';

import { opensPage, pathOf } from './visit';

const visit = { method: 'get' as const, async: false, only: [], except: [] };

test('only a full visit opens a page, not a poll, a list reload or a form', () => {
    expect(opensPage(visit)).toBe(true);
    expect(opensPage({ ...visit, only: ['deployments'] })).toBe(false);
    expect(opensPage({ ...visit, except: ['log'] })).toBe(false);
    expect(opensPage({ ...visit, async: true })).toBe(false);
    expect(opensPage({ ...visit, method: 'post' })).toBe(false);
});

test("a page's path has neither its query nor the skip link's hash", () => {
    expect(pathOf('/hosts#main')).toBe('/hosts');
    expect(pathOf('/hosts?hosts.q=a#main')).toBe('/hosts');
});
