import { expect, test } from 'vite-plus/test';

import { changedSpan, clampLines, codeSize, readLines, wholeLine } from './editorLines';

test('a height is a whole number of lines from 4 to 60', () => {
    expect([1, 4, 17.6, 60, 900].map(clampLines)).toEqual([4, 4, 18, 60, 60]);
});

test('a remembered height that makes no sense is forgotten', () => {
    expect([null, '', 'tall', 'NaN'].map(readLines)).toEqual([null, null, null, null]);
    expect(['24', '2', '1e9'].map(readLines)).toEqual([24, 4, 60]);
});

test('lines are whole pixels tall at every browser font', () => {
    expect(codeSize(16)).toEqual({ fontSize: 12, lineHeight: 19 });
    expect(codeSize(32)).toEqual({ fontSize: 24, lineHeight: 38 });
    for (const root of [9, 13, 17, 20, 25]) expect(codeSize(root).lineHeight % 1).toBe(0);
});

test('scrolling settles on the nearest whole line', () => {
    expect([0, 9, 10, 28.4, 38].map((top) => wholeLine(top, 19))).toEqual([0, 0, 19, 19, 38]);
});

const texts = [
    ['a: 1\nb: 2\nc: 3\n', 'a: 1\nb: 20\nc: 3\n'],
    ['', 'services:\n'],
    ['services:\n', ''],
    ['same', 'same'],
    ['aaa', 'aaaaa'],
    ['x\r\ny\r\n', 'x\r\n\r\ny\r\n'],
    ['name: 😀\n', 'name: 😁\n'],
    ['имя: один\n', 'имя: два\n'],
];

test('replacing only the changed stretch gives the other text', () => {
    for (const [from, to] of texts) {
        const { start, end, text } = changedSpan(from, to);
        expect(from.slice(0, start) + text + from.slice(end)).toBe(to);
        expect(end).toBeGreaterThanOrEqual(start);
    }
});

test('the changed stretch is no longer than it has to be and never half a character', () => {
    expect(changedSpan('a: 1\nb: 2\nc: 3\n', 'a: 1\nb: 5\nc: 3\n')).toEqual({ start: 8, end: 9, text: '5' });
    expect(changedSpan('same', 'same')).toEqual({ start: 4, end: 4, text: '' });
    expect(changedSpan('name: 😀\n', 'name: 😁\n')).toEqual({ start: 6, end: 8, text: '😁' });
    expect(changedSpan('a\r\nb', 'a\r\n\r\nb').text).toBe('\r\n');
});
