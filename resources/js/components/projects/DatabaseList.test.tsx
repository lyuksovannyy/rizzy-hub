import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, test, vi } from 'vite-plus/test';

import DatabaseList from '@/components/projects/DatabaseList';
import type { DatabaseRow } from '@/types/inventories';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<object>()),
    Link: 'a',
    usePage: () => ({ props: {}, url: '/projects/1' }),
}));

afterEach(() => vi.unstubAllGlobals());

const row = (standing: string) =>
    ({
        uuid: 'db',
        name: 'orders',
        status: 'running',
        seen: null,
        engine: 'postgres',
        version: '17',
        server: null,
        backup: { standing, detail: null, reason: null, last_good_at: null, next_at: null, notes: [] },
        backup_schedule: 'daily',
    }) as unknown as DatabaseRow;

test('on a phone a database says that its backup is too old, and nothing while it is fine', () => {
    vi.stubGlobal('window', { innerWidth: 390, location: { search: '', href: 'http://hub/projects/1' } });
    vi.stubGlobal('document', { documentElement: {} });
    vi.stubGlobal('getComputedStyle', () => ({ fontSize: '16px' }));
    const said = (standing: string) =>
        renderToStaticMarkup(<DatabaseList databases={[row(standing)]} engines={[]} />)
            .replaceAll(/<[^>]*>/g, ' ')
            .replaceAll(/\s+/g, ' ');

    expect(said('stale')).toContain('Backups: Too old');
    expect(said('protected')).not.toContain('Backups');
});
