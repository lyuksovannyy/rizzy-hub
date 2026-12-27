import { expect, test } from 'vite-plus/test';

import { downloadUrl, filesUrl, groupOf, mixesLineBreaks, placeOf, stepsTo, volumePath, withMark } from './volumeFiles';

test('any name survives the address bar', () => {
    const base = volumePath({ id: 'local' }, 'wiki_data');

    expect(filesUrl(base, '')).toBe('/volumes/local/wiki_data/files');
    const url = new URL(filesUrl(base, 'a b/50%&x=#1+\n', true), 'http://hub.test');
    expect(url.searchParams.get('path')).toBe('a b/50%&x=#1+\n');
    expect(url.searchParams.get('edit')).toBe('1');
    expect(downloadUrl(base, '')).toBe('/volumes/local/wiki_data/files/download');
});

test('a path is taken apart', () => {
    expect(placeOf('app.ini')).toEqual({ folder: '', name: 'app.ini' });
    expect(placeOf('etc/conf/app.ini')).toEqual({ folder: 'etc/conf', name: 'app.ini' });
    expect(stepsTo('')).toEqual([]);
    expect(stepsTo('etc/conf')).toEqual([
        { name: 'etc', path: 'etc' },
        { name: 'conf', path: 'etc/conf' },
    ]);
});

test('a link counts as what it leads to', () => {
    expect(groupOf({ kind: 'link', leads_to: 'folder' })).toBe('folder');
    expect(groupOf({ kind: 'link', leads_to: null })).toBe('other');
    expect(groupOf({ kind: 'file', leads_to: null })).toBe('file');
    expect(groupOf({ kind: 'other', leads_to: null })).toBe('other');
});

test('what the editor does to a text is known', () => {
    expect(withMark('\uFEFFa', 'b')).toBe('\uFEFFb');
    expect(withMark('a', 'b')).toBe('b');
    expect(mixesLineBreaks('a\r\nb\n')).toBe(true);
    expect(mixesLineBreaks('\na\r\n')).toBe(true);
    expect(mixesLineBreaks('a\r\nb\r\n')).toBe(false);
    expect(mixesLineBreaks('a\nb\n')).toBe(false);
});
