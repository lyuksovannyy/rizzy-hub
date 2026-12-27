import { expect, test } from 'vitest';

import { inShort, pushedOut } from './backups';

test('settings in short', () => {
    expect(inShort({ schedule: 'daily', hour: 3, keep: 3 })).toBe('daily at 03:00, keep 3');
    expect(inShort({ schedule: 'weekly', hour: 14, keep: 10 })).toBe('weekly at 14:00, keep 10');
});

test('more than the usual one that goes is told, saved or not', () => {
    // Seven, and the next one makes eight.
    expect(pushedOut([7], 3)).toBe(5);
    expect(pushedOut([4], 3)).toBe(2);
    // The second service only replaces its oldest one.
    expect(pushedOut([7, 3, 0], 3)).toBe(5);
});

test('one for one, room to spare and a number being typed say nothing', () => {
    expect(pushedOut([3], 3)).toBe(0);
    expect(pushedOut([2], 3)).toBe(0);
    expect(pushedOut([7], Number.NaN)).toBe(0);
    expect(pushedOut([7], 0)).toBe(0);
});
