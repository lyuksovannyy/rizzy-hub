import { expect, test } from 'vite-plus/test';

import { volumeColumns, volumeGroupings } from '@/components/services/OverviewTab';
import { arrange } from '@/lib/list';
import type { ServiceVolume } from '@/lib/serviceVolumes';

const volume = (source: string, kind: ServiceVolume['kind']): ServiceVolume => ({
    source,
    name: source,
    kind,
    declared: true,
    users: [],
});

test('volumes are listed by kind, the service’s own first and host paths last', () => {
    const rows = [
        volume('/srv/media', 'bind'),
        volume('shared', 'external'),
        volume('ab12', 'unnamed'),
        volume('data', 'named'),
    ];
    const query = { q: '', filters: {}, sort: [], group: 'kind', page: 1, size: 10 as const };
    const { groups } = arrange(rows, { fields: volumeColumns, groupings: volumeGroupings }, query);

    expect(groups.map(({ label }) => label)).toEqual(['Named', 'Unnamed', 'Shared with other services', 'Host path']);
});
