import { afterEach, expect, test, vi } from 'vite-plus/test';

import { isSearchKey } from './searchKey';

const press = (keys: Partial<KeyboardEvent>, page: { dialog?: boolean; terminal?: boolean } = {}) => {
    vi.stubGlobal('document', {
        querySelector: () => (page.dialog ? {} : null),
        activeElement: { closest: () => (page.terminal ? {} : null) },
    });
    return isSearchKey(keys as KeyboardEvent);
};
afterEach(() => vi.unstubAllGlobals());

test('Ctrl+K and ⌘K search, whatever the case, and nothing near them does', () => {
    expect(press({ key: 'k', ctrlKey: true })).toBe(true);
    expect(press({ key: 'K', metaKey: true })).toBe(true);
    expect(press({ key: 'k' })).toBe(false);
    expect(press({ key: 'k', ctrlKey: true, shiftKey: true })).toBe(false);
    expect(press({ key: 'j', ctrlKey: true })).toBe(false);
});

test('an open dialog and a terminal keep the keyboard', () => {
    expect(press({ key: 'k', ctrlKey: true }, { dialog: true })).toBe(false);
    expect(press({ key: 'k', ctrlKey: true }, { terminal: true })).toBe(false);
});
