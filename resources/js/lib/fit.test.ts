import { expect, test } from 'vite-plus/test';

import { fitting, fittingIn, rowsToShow } from './fit';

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

test('a box with a height gets as many lines as stand in it whole', () => {
    const widths = [60, 60, 60];
    const size = { width: 100, line: 20, gap: 10, rowGap: 2, more: { width: 20, height: 24 } };
    expect(fittingIn(widths, { ...size, height: 64 })).toBe(3);
    // Half of the third line is no line.
    expect(fittingIn(widths, { ...size, height: 55 })).toBe(2);
    // Two lines have room, but not with the higher "+N" on the second.
    expect(fittingIn(widths, { ...size, height: 45 })).toBe(1);
    expect(fittingIn(widths, { ...size, height: 5 })).toBe(1);
});

test('rows that matter are never left out while another one is shown', () => {
    const rows = [30, 30, 30, 30, 30];
    const none = rows.map(() => false);
    const space = { room: 100, more: 32 };
    expect(rowsToShow(rows, none, { ...space, room: 150 })).toEqual([true, true, true, true, true]);
    expect(rowsToShow(rows, none, space)).toEqual([true, true, false, false, false]);
    // They keep their place; the healthy ones give way from the end.
    expect(rowsToShow(rows, [false, false, false, true, false], space)).toEqual([true, false, false, true, false]);
    expect(rowsToShow(rows, [false, true, false, true, true], space)).toEqual([false, true, false, true, false]);
    // A high one that matters and doesn't fit is not passed over for a healthy one either.
    expect(rowsToShow([30, 80, 30], [false, true, false], space)).toEqual([false, false, false]);
});
