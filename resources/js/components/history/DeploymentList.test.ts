import { expect, test } from 'vite-plus/test';

import { actionsOf, ofEveryService, ofService } from '@/components/history/DeploymentList';
import { nameOf } from '@/components/ui/list/cells';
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
    images: ['wiki:2'],
    cancelling: false,
    past_cancelling: false,
    current: false,
    restores: null,
    rollback: null,
    has_snapshot: false,
    service: { uuid: 's', name: 'Wiki', icon: null, color: null },
    project: { uuid: 'p', name: 'Lab', icon: null, color: null },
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

test('a deployment is offered only what can still be brought back', () => {
    const labels = (change: Partial<DeploymentRow>) => {
        const { primary, menu = [] } = actionsOf({ ...row('deploy', 'manual'), ...change }, null, () => {});
        return [primary, ...menu].flatMap((action) => (action ? [action.label] : []));
    };

    expect(labels({ has_snapshot: true, rollback: { reason: null } })).toEqual(['Roll back to this']);
    expect(labels({ has_snapshot: true, rollback: { reason: 'Its images are gone.' } })).toEqual([
        'Bring back its settings',
    ]);
    expect(labels({ has_snapshot: true, status: 'failed' })).toEqual(['Bring back its settings']);
    // From before the hub kept what a rollback needs: no menu that opens on a dead entry.
    expect(labels({ rollback: { reason: 'It is from before.' } })).toEqual([]);
});

test('a cancel that was asked for says when it takes hold', () => {
    const running = { ...row('deploy', 'manual'), status: 'running' as const, cancelling: true };
    expect(actionsOf(running, null, () => {}).primary).toMatchObject({
        label: 'Cancel deploy',
        reason: 'It stops after the command that runs now, or once its machine lets it.',
    });
});

test('what runs now leads a service, whatever it is', () => {
    const byAction = ofService.groupings[0];
    expect(byAction.key({ ...row('stop', 'manual'), status: 'running' })).toBe(byAction.groups?.[0].key);
    expect(byAction.key(row('deploy', 'rollback'))).toBe('rollback');
});

test('a deployment is named by its time, its version and who started it', () => {
    const called = (change: Partial<DeploymentRow>) =>
        nameOf<DeploymentRow>(ofService.columns[0], { ...row('deploy', 'manual'), ...change });
    expect(called({})).toMatch(/2026.*, wiki:2, By hand$/);
    expect(called({ commit: '0123456789abcdef', trigger: 'push' })).toMatch(/, 0123456789ab, Git push$/);
    expect(called({ images: [], trigger: null })).not.toMatch(/, $/);
});
