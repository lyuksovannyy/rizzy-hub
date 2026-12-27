import { expect, test } from 'vite-plus/test';

import { forgetUnsaved, keepUnsaved, signedIn, unsavedPaths, unsavedText } from './unsavedText';

const typed = (base: string, path: string, text = 'port = 2') => ({
    base,
    path,
    text,
    content: 'port = 1',
    checksum: 'abc',
});

test('what was typed is found again until it is saved or discarded', () => {
    keepUnsaved(1, typed('/volumes/local/wiki', 'conf/app.ini'));
    keepUnsaved(1, typed('/volumes/local/wiki', 'conf/app.ini', 'port = 3'));
    keepUnsaved(1, typed('/volumes/local/blog', 'app.ini'));

    expect(unsavedText('/volumes/local/wiki', 'conf/app.ini')?.text).toBe('port = 3');
    expect(unsavedText('/volumes/local/wiki', 'app.ini')).toBeUndefined();
    expect(unsavedPaths('/volumes/local/wiki')).toEqual(['conf/app.ini']);

    forgetUnsaved('/volumes/local/wiki', 'conf/app.ini');
    expect(unsavedPaths('/volumes/local/wiki')).toEqual([]);
    expect(unsavedPaths('/volumes/local/blog')).toEqual(['app.ini']);
});

test('nobody finds what somebody else typed', () => {
    keepUnsaved(1, typed('/volumes/local/wiki', 'app.ini'));
    signedIn(1);
    expect(unsavedPaths('/volumes/local/wiki')).toEqual(['app.ini']);

    signedIn(null);
    signedIn(1);
    expect(unsavedPaths('/volumes/local/wiki')).toEqual([]);
});
