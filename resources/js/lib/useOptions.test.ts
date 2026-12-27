import { expect, test } from 'vite-plus/test';

import { answerKey, nextOption } from './useOptions';

test('arrow keys wrap around, and from nothing they start at the near end', () => {
    expect(nextOption(-1, 'ArrowDown', 3)).toBe(0);
    expect(nextOption(-1, 'ArrowUp', 3)).toBe(2);
    expect(nextOption(2, 'ArrowDown', 3)).toBe(0);
    expect(nextOption(0, 'ArrowUp', 3)).toBe(2);
    expect(nextOption(1, 'ArrowUp', 3)).toBe(0);
    expect(nextOption(-1, 'ArrowDown', 0)).toBe(-1);
});

test('Enter picks what is highlighted and otherwise belongs to the form', () => {
    expect(answerKey('Enter', { active: 1, count: 3 })).toEqual({ pick: 1 });
    expect(answerKey('Enter', { active: -1, count: 3 })).toBeNull();
    expect(answerKey('Enter', { active: -1, count: 0 })).toBeNull();
});

test('a disabled option can be reached but not picked, and Enter on it submits nothing', () => {
    const isDisabled = (index: number) => index === 1;
    expect(answerKey('ArrowDown', { active: 0, count: 3, isDisabled })).toEqual({ move: 1 });
    expect(answerKey('Enter', { active: 1, count: 3, isDisabled })).toBe('nothing');
});

test('Home, End and letters are left to the text', () => {
    for (const key of ['Home', 'End', 'a', 'Tab', 'Escape']) {
        expect(answerKey(key, { active: 0, count: 3 })).toBeNull();
    }
});
