import { expect, test } from 'vite-plus/test';

import { calledName, shownName } from '@/lib/containers';

test('a sentence about a container says which one it means', () => {
    const web = { name: 'Web', icon: null };
    expect(shownName('wiki-ab12cd-web', web)).toBe('Web');
    expect(calledName('wiki-ab12cd-web', web)).toBe('Web (wiki-ab12cd-web)');
    for (const plain of [null, undefined, { name: null, icon: 'tv' }, { name: 'plex', icon: null }]) {
        expect(calledName('plex', plain)).toBe('plex');
    }
});
