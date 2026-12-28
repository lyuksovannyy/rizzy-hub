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

    test('calls a host open only when no rule of its own says who gets in', () => {
        const rule = (kind: string) => ({ value: kind, name: 'Family', kind, readable: true });
        const access = (of: object) => {
            const host = { guard: 'open', middlewares: [], middlewares_pending: false, server: {}, ...of };
            return hostColumns([], [])
                .find(({ id }) => id === 'guard')
                ?.value(host as unknown as Host);
        };

        expect(access({})).toEqual(['open']);
        expect(access({ middlewares: [rule('compress')], middlewares_pending: true })).toEqual(['open']);
        expect(access({ middlewares: [rule('basic_auth')] })).toEqual(['basic_auth']);
        expect(access({ guard: 'guarded', middlewares: [rule('ip_allow')] })).toEqual(['guarded', 'ip_allow']);
        expect(access({ middlewares: [rule('ip_allow')], middlewares_pending: true })).toEqual(['pending', 'ip_allow']);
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
