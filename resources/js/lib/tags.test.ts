import { expect, test } from 'vite-plus/test';

import { finishedTags, matchingTags, pastedInto, typeTags, withTags } from '@/lib/tags';

const known = [
    { tag: 'Home lab', count: 2 },
    { tag: 'infra', count: 1 },
];
const limits = { known, max: 3, longest: 6 };

test('a space or a comma ends a tag, a space inside does not', () => {
    expect(finishedTags('infra')).toEqual({ tags: [], rest: 'infra' });
    expect(finishedTags('infra ')).toEqual({ tags: ['infra '], rest: '' });
    expect(finishedTags(' ')).toEqual({ tags: [], rest: '' });
    expect(finishedTags('home lab')).toEqual({ tags: [], rest: 'home lab' });
    expect(finishedTags('home lab, web, d')).toEqual({ tags: ['home lab', ' web'], rest: 'd' });
});

test('tags are added once, in the spelling in use, up to the limit', () => {
    expect(withTags([], [' INFRA ', 'infra', ''], limits)).toEqual(['infra']);
    expect(withTags(['a b'], ['A B', 'музыка дома'], limits)).toEqual(['a b', 'музыка']);
    expect(withTags(['a', 'b'], ['c', 'd'], limits)).toEqual(['a', 'b', 'c']);
});

test('a tag of the longest length still ends with a space or a comma', () => {
    const typing = (text: string) => typeTags([], text, limits);
    expect(typing('abcdef')).toEqual({ tags: [], typed: 'abcdef', refused: false });
    expect(typing('abcdefg')).toEqual({ tags: [], typed: 'abcdef', refused: false });
    expect(typing('abcdef ')).toEqual({ tags: ['abcdef'], typed: '', refused: false });
    expect(typing('abcdef,')).toEqual({ tags: ['abcdef'], typed: '', refused: false });
});

test('a full field takes no text and says so', () => {
    const full = ['a', 'b', 'c'];
    expect(typeTags(full, 'd', limits)).toEqual({ tags: full, typed: '', refused: true });
    expect(typeTags(full, ' ', limits)).toEqual({ tags: full, typed: '', refused: false });
    expect(typeTags(['a', 'b'], 'c ', limits)).toEqual({ tags: full, typed: '', refused: false });
    expect(typeTags(['a', 'b'], 'c, d, e', limits)).toEqual({ tags: full, typed: '', refused: true });
    expect(typeTags(['a', 'b'], 'B, c,', limits)).toEqual({ tags: full, typed: '', refused: false });
});

test('pasted tags join what is typed already, where the cursor is', () => {
    const tags = (text: string) => typeTags([], `${text},`, { known: [], max: 8, longest: 24 }).tags;
    expect(tags(pastedInto('home', 'media, backup', 4, 4))).toEqual(['home', 'media', 'backup']);
    expect(tags(pastedInto('home', ' media\nbackup', 4, 4))).toEqual(['home', 'media', 'backup']);
    // One tag goes on where the word stopped.
    expect(tags(pastedInto('back', 'up,', 4, 4))).toEqual(['backup']);
    expect(pastedInto('ab', 'x, y', 1, 1)).toBe('ax, yb');
    expect(tags(pastedInto('home', 'media, backup', 0, 4))).toEqual(['media', 'backup']);
    expect(typeTags([], `${pastedInto('web', ', db', 3, 3)},`, limits).tags).toEqual(['web', 'db']);
});

test('the list follows what is typed', () => {
    expect(matchingTags(known, '')).toHaveLength(2);
    expect(matchingTags(known, 'LAB')).toEqual([known[0]]);
});

test('tags that start with what is typed come first', () => {
    const tags = ['games', 'home', 'media', 'metal'].map((tag) => ({ tag, count: 1 }));
    expect(matchingTags(tags, 'Me').map(({ tag }) => tag)).toEqual(['media', 'metal', 'games', 'home']);
});
