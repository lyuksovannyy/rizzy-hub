import { expect, test } from 'vite-plus/test';

import { reachFor, reachSentence } from '@/lib/reach';

test('the name decides who can open it', () => {
    expect(['blog.linky.you', 'nas.lan', 'NAS.Home.', 'wiki.internal', 'nas'].map(reachFor)).toEqual([
        'public',
        'lan',
        'lan',
        'internal',
        null,
    ]);
});

test('a local name says when no DNS server answers it on the local network', () => {
    expect(reachSentence('public', false)).toBe('Available on the internet');
    expect(reachSentence('lan')).toBe('Available on your local network and inside WireGuard');
    expect(reachSentence('lan', false)).toMatch(/^Only inside WireGuard: no DNS server/);
    expect(reachSentence('internal')).toMatch(/^Only inside WireGuard: the servers/);
});
