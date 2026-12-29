import { expect, test } from 'vite-plus/test';

import {
    changedSpan,
    clampLines,
    codeSize,
    draggedLines,
    placeAt,
    readLines,
    startOfLine,
    steppedLines,
    textInField,
    wholeLine,
} from './editorLines';

test('a height is a whole number of lines from 4 to 60', () => {
    expect([1, 4, 17.6, 60, 900].map(clampLines)).toEqual([4, 4, 18, 60, 60]);
});

test('dragging the edge changes the height by whole lines, within the limits', () => {
    expect([0, 9, 10, -19, 38].map((moved) => draggedLines(18, moved, 19))).toEqual([18, 18, 19, 17, 20]);
    expect([-9000, 9000].map((moved) => draggedLines(18, moved, 19))).toEqual([4, 60]);
});

test('arrows move the edge by one line and Page keys by five, no other key does', () => {
    const keys = ['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'a'];
    expect(keys.map((key) => steppedLines(18, key))).toEqual([17, 19, 13, 23, null, null]);
    expect([steppedLines(4, 'PageUp'), steppedLines(58, 'PageDown')]).toEqual([4, 60]);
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

test('a text nobody typed in leaves the plain field as it went in, line endings included', () => {
    for (const text of ['', 'a: 1', 'a: 1\nb: 2\n', 'a: 1\r\nb: 2\r\n', 'a: 1\r\nb: 2\n', 'a\rb']) {
        expect(textInField(text, text.replace(/\r\n?/g, '\n'))).toBe(text);
    }
});

test('a text edited in the plain field keeps the line endings it was opened with', () => {
    expect(textInField('a: 1\r\nb: 2\r\n', 'a: 1\nb: 20\n')).toBe('a: 1\r\nb: 20\r\n');
    expect(textInField('a: 1\nb: 2\n', 'a: 1\nb: 20\n')).toBe('a: 1\nb: 20\n');
    expect(textInField('a\r\nb\nc\n', 'a\nb\nd\n')).toBe('a\nb\nd\n');
    expect(textInField('', 'a\nb')).toBe('a\nb');
});

test('the caret of the plain field is found again by line and column', () => {
    expect([0, 3, 5, 9].map((offset) => placeAt('a: 1\nb: 2', offset))).toEqual([
        { lineNumber: 1, column: 1 },
        { lineNumber: 1, column: 4 },
        { lineNumber: 2, column: 1 },
        { lineNumber: 2, column: 5 },
    ]);
});

test('a line is found where it begins, and one past the end is the last one', () => {
    expect(startOfLine('a\nbcd\n\ne', 3)).toEqual({ offset: 6, lineNumber: 3 });
    expect(startOfLine('a\nbcd\n\ne', 9)).toEqual({ offset: 7, lineNumber: 4 });
    expect(startOfLine('', 4)).toEqual({ offset: 0, lineNumber: 1 });
});
