import { describe, expect, test } from 'vite-plus/test';

import { hostColumns } from './hosts';
import type { Host } from './hosts';

describe('hostColumns', () => {
    test('finds a host by the machine its proxy runs on, whose id nobody types', () => {
        const host = { server: { uuid: '0198-aa', name: 'vps-fra' } } as Host;
        const proxy = hostColumns([host], []).find(({ id }) => id === 'proxy');
        const { searchable } = proxy ?? {};

        expect(typeof searchable === 'function' && searchable(host)).toBe('vps-fra');
    });
});
