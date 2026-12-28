import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test, vi } from 'vite-plus/test';

import ProjectCard, { machinesOf } from '@/components/projects/ProjectCard';
import { linesIn } from '@/components/projects/ServiceChips';
import type { ProjectRow } from '@/types/inventories';

vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    usePage: () => ({ props: { this_machine: null } }),
}));

const plain = { icon: null, color: null };
const nas = { uuid: 'nas', name: 'nas', icon: null, color: 'teal' as const };
const service = (name: string, status: string, server: typeof nas | null = null) => ({
    uuid: name,
    name,
    status,
    busy: false,
    server,
    ...plain,
});
const project = (services: ProjectRow['services']): ProjectRow => ({
    ...plain,
    uuid: 'lab',
    name: 'Lab',
    tags: ['infra'],
    summary: 'What runs at home',
    services,
    databases: 0,
    backup_enabled: false,
    backup_schedule: 'daily',
    backup_hour: 3,
    backup_keep: 3,
    backup_followers: [],
    created_at: '2026-12-01T10:00:00Z',
    updated_at: '2026-12-01T10:00:00Z',
});
const words = (row: ProjectRow) =>
    renderToStaticMarkup(<ProjectCard project={row} actions={null} pending={null} />)
        .replaceAll(/<[^>]*>/g, ' ')
        .replaceAll(/\s+/g, ' ');

test('a card names its services worst first, and says in words what is wrong', () => {
    const text = words(
        project([
            service('Blog', 'running'),
            service('Wiki', 'down'),
            service('Photos', 'unhealthy'),
            service('Films', 'running'),
        ]),
    );
    expect(text).toMatch(/Photos Unhealthy .*Wiki Down .*Blog .*Films/);
    expect(text).not.toContain('Blog Healthy');
    expect(text).toContain('2 healthy 1 unhealthy 1 down');
});

test('a card without services says so and counts nothing', () => {
    const text = words(project([]));
    expect(text).toContain('No services');
    expect(text).not.toContain('healthy');
});

test('a machine is named once, however many services it has', () => {
    const row = project([
        service('Blog', 'running'),
        service('Wiki', 'running', nas),
        service('Photos', 'running', nas),
    ]);
    expect(machinesOf(row)).toEqual([null, nas]);
    expect(words(row).match(/ nas /g)).toHaveLength(1);
});

test('a card its neighbours make higher has room for more lines of services', () => {
    expect(linesIn(54, 24, 6)).toBe(2);
    expect(linesIn(83, 24, 6)).toBe(2);
    expect(linesIn(84, 24, 6)).toBe(3);
    expect(linesIn(20, 24, 6)).toBe(2);
    expect(linesIn(200, 0, 0)).toBe(2);
});
