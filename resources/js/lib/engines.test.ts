import { describe, expect, it } from 'vite-plus/test';

import { engineLabel, engineOptions } from '@/lib/engines';

const engines = [
    { key: 'postgres', label: 'PostgreSQL', brand: 'postgresql', offered: true },
    { key: 'mysql', label: 'MySQL', brand: 'mysql', offered: false },
];

describe('engines', () => {
    it('names an engine as the hub does, and an unknown one by its key', () => {
        expect(engineLabel(engines, 'postgres')).toBe('PostgreSQL');
        expect(engineLabel(engines, 'cockroach')).toBe('cockroach');
    });

    it('offers every engine as a filter, also one that can no longer be added', () => {
        expect(engineOptions(engines)).toEqual([
            { value: 'postgres', label: 'PostgreSQL' },
            { value: 'mysql', label: 'MySQL' },
        ]);
    });
});
