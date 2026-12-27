import { expect, test } from 'vite-plus/test';

import { fitting } from './fit';

const box = { room: 100, rows: 1, gap: 10, more: 20 };

test('all of them, when they fit without a "+N"', () => {
    expect(fitting([30, 60], box)).toBe(2);
    expect(fitting([], box)).toBe(0);
});

test('one gives way when the "+N" would not fit behind it', () => {
    // 30 + 10 + 60 fills the line, so the "+1" takes the place of the second.
    expect(fitting([30, 60, 30], box)).toBe(1);
    expect(fitting([30, 30, 30], box)).toBe(2);
});

test('the "+N" stands on the last line, and the lines before it are filled', () => {
    expect(fitting([50, 40, 50, 40, 50], { ...box, rows: 2 })).toBe(3);
    expect(fitting([50, 40, 60, 60], { ...box, rows: 2 })).toBe(3);
});

test('one that is wider than the box takes a line, and one is always shown', () => {
    expect(fitting([300, 30, 30], { ...box, rows: 2 })).toBe(3);
    expect(fitting([300, 30], box)).toBe(1);
});
