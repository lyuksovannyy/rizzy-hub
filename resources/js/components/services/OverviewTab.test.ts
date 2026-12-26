import { expect, test } from 'vite-plus/test';

import { volumeColumns, volumeGroupings } from '@/components/services/OverviewTab';
import { arrange } from '@/lib/list';
import type { Volume } from '@/types';

const volume = (source: string, kind: Volume['kind']): Volume => ({ service: 'web', target: '/data', source, kind });

test('volumes are listed by kind, the backed up ones first', () => {
    const rows = [volume('/srv/media', 'bind'), volume('shared', 'external'), volume('data', 'named')];
    const query = { q: '', filters: {}, sort: [], group: 'kind', page: 1, size: 10 as const };
    const { groups } = arrange(rows, { fields: volumeColumns, groupings: volumeGroupings }, query);

    expect(groups.map(({ label }) => label)).toEqual(['Named', 'Shared with other services', 'Host path']);
});
