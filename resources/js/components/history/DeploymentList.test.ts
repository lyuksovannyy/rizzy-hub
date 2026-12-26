import { expect, test } from 'vite-plus/test';

import { ofEveryService, ofService } from '@/components/history/DeploymentList';
import { optionsFor } from '@/lib/list';
import type { DeploymentRow } from '@/types/history';

const row = (action: DeploymentRow['action'], trigger: DeploymentRow['trigger']): DeploymentRow => ({
    uuid: `${action}-${trigger}`,
    action,
    trigger,
    status: 'succeeded',
    reason: null,
    created_at: '2026-12-26T10:00:00Z',
    finished_at: '2026-12-26T10:01:00Z',
    day: '2026-12-26',
    commit: null,
    cancelling: false,
    current: false,
    restores: null,
    rollback: null,
    has_snapshot: false,
    service: { uuid: 's', name: 'Wiki' },
    project: { uuid: 'p', name: 'Lab' },
});

test('no filter offers the same choice twice', () => {
    const rows = [row('deploy', 'manual'), row('deploy', 'rollback'), row('stop', 'manual'), row('remove', 'hub')];

    for (const { columns } of [ofService, ofEveryService([{ uuid: 'p', name: 'Lab' }])]) {
        for (const column of columns.filter(({ filter }) => filter?.kind === 'multi')) {
            const labels = optionsFor(rows, column, []).map(({ label }) => label);
            expect(new Set(labels).size, `${column.label}: ${labels.join(', ')}`).toBe(labels.length);
        }
    }
});
