import { describe, expect, test } from 'vite-plus/test';

import { hostColumns, hostGroupings } from './hosts';
import type { Host } from './hosts';

describe('hostColumns', () => {
    test('finds a host by the machine its proxy runs on, whose id nobody types', () => {
        const host = { server: { uuid: '0198-aa', name: 'vps-fra' }, middlewares: [] } as unknown as Host;
        const proxy = hostColumns([host], []).find(({ id }) => id === 'proxy');
        const { searchable } = proxy ?? {};

        expect(typeof searchable === 'function' && searchable(host)).toBe('vps-fra');
    });

    test('filters and groups only by what people look for a host by', () => {
        const filtered = hostColumns([], []).filter(({ filter }) => filter);

        expect(filtered.map(({ label }) => label)).toEqual([
            'Reach',
            'Protocol',
            'Sign-in',
            'Middlewares',
            'Certificate',
            'Proxy',
            'Domain',
            'Project',
        ]);
        expect(hostGroupings([], [], []).map(({ label }) => label)).toEqual(['Reach', 'Domain', 'Proxy', 'Project']);
    });
});
