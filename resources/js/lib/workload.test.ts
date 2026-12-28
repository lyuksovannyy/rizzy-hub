import { expect, test } from 'vite-plus/test';

import { byContainerUrgency, byUrgency, isOff, isWorking, summarise } from '@/lib/workload';

const of = (...statuses: string[]) => statuses.map((status) => ({ status }));

test('a failed deploy does not mean that nothing runs', () => {
    expect(['new', 'stopped'].every(isOff)).toBe(true);
    expect(['failed', 'down', 'partial', 'running'].some(isOff)).toBe(false);
});

test('an update is work like a deploy', () => {
    expect(['updating', 'deploying', 'stopping', 'restoring', 'removing'].every(isWorking)).toBe(true);
    expect(['restarting', 'running', 'failed'].some(isWorking)).toBe(false);
});

test('the worst comes first, and what nobody knows comes last', () => {
    const sorted = (statuses: string[], by: typeof byUrgency) =>
        of(...statuses)
            .sort((a, b) => by(a) - by(b))
            .map(({ status }) => status);

    expect(sorted(['running', 'half_way', 'starting', 'exited', 'dead', 'unhealthy'], byContainerUrgency)).toEqual([
        'dead',
        'unhealthy',
        'exited',
        'starting',
        'running',
        'half_way',
    ]);
    expect(sorted(['half_way', 'running', 'down', 'unhealthy', 'failed'], byUrgency)).toEqual([
        'failed',
        'unhealthy',
        'down',
        'running',
        'half_way',
    ]);
});

test('services are counted by how they are, healthy first and then the worst', () => {
    const line = (...statuses: string[]) => summarise(of(...statuses)).map(({ count, label }) => `${count} ${label}`);

    expect(line('stopped', 'running', 'down', 'running', 'missing', 'failed', 'running')).toEqual([
        '3 healthy',
        '1 failed',
        '2 down',
        '1 stopped',
    ]);
    expect(line('new', 'partial', 'updating', 'restarting', 'unhealthy')).toEqual([
        '1 unhealthy',
        '1 partly down',
        '1 restarting',
        '1 updating',
        '1 not deployed',
    ]);
    expect(line()).toEqual([]);
    expect(line('needs-attention')).toEqual(['1 needs attention']);
    expect(line('needs-attention', 'needs-attention')).toEqual(['2 need attention']);
    // Nobody knows what it is, so it isn't healthy.
    expect(line('running', 'half_way')).toEqual(['1 healthy', '1 half way']);
});
