import { expect, test } from 'vite-plus/test';

import { finishedTags, matchingTags, withTags } from '@/lib/tags';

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

test('the list follows what is typed', () => {
    expect(matchingTags(known, '')).toHaveLength(2);
    expect(matchingTags(known, 'LAB')).toEqual([known[0]]);
});
