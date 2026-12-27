import { expect, test } from 'vitest';

import { inShort, pushedOut } from './backups';

test('settings in short', () => {
    expect(inShort({ schedule: 'daily', hour: 3, keep: 3 })).toBe('daily at 03:00, keep 3');
    expect(inShort({ schedule: 'weekly', hour: 14, keep: 10 })).toBe('weekly at 14:00, keep 10');
});

test('a lower number says how many backups go', () => {
    // Seven, and the next one makes eight.
    expect(pushedOut([7], 3, 7)).toBe(5);
    expect(pushedOut([7, 3, 0], 3, 7)).toBe(6);
    expect(pushedOut([2], 3, 7)).toBe(0);
});

test('the same or a higher number, and one being typed, says nothing', () => {
    expect(pushedOut([3], 3, 3)).toBe(0);
    expect(pushedOut([3], 7, 3)).toBe(0);
    expect(pushedOut([3], Number.NaN, 3)).toBe(0);
    expect(pushedOut([3], 0, 3)).toBe(0);
});
