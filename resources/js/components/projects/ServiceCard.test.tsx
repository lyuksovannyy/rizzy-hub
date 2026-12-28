import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test, vi } from 'vite-plus/test';

import ServiceCard from '@/components/projects/ServiceCard';
import { isGathered } from '@/components/projects/ServiceList';
import type { ServiceRow } from '@/types/inventories';

vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { on: () => {} },
    usePage: () => ({ props: { this_machine: null } }),
}));

const blog: ServiceRow = {
    uuid: 'blog',
    name: 'Blog',
    icon: null,
    color: null,
    own_icon: null,
    app_icon: null,
    blank: false,
    app_name: 'blog-abc123',
    summary: 'What visitors see',
    status: 'running',
    server: { uuid: 'nas', name: 'nas', icon: null, color: 'teal' },
    repository: null,
    branch: null,
    commit: null,
    internal_host: 'lab-blog-abc123.internal',
    backup_schedule: 'off',
    backup: null,
    domains: ['blog.example.com'],
    address: 'blog.example.com',
    engines: [],
    last_deploy: { status: 'succeeded', at: '2026-12-01T10:00:00Z' },
    created_at: '2026-12-01T10:00:00Z',
    updated_at: '2026-12-01T10:00:00Z',
};
const words = (row: Partial<ServiceRow>, { showMachine = true, pending = null as string | null } = {}) =>
    renderToStaticMarkup(
        <ServiceCard service={{ ...blog, ...row }} actions={null} pending={pending} showMachine={showMachine} />,
    )
        .replaceAll('<wbr/>', '')
        .replaceAll(/<[^>]*>/g, ' ')
        .replaceAll(/\s+/g, ' ');

test('a card says how the service is, where it answers and where it runs', () => {
    const text = words({});
    expect(text).toMatch(/Blog Healthy What visitors see blog\.example\.com .* nas Last deploy/);
    expect(text).not.toContain('Succeeded');
});

test('a service that is fine still tells that its last deploy failed', () => {
    const last_deploy = { status: 'failed', at: '2026-12-01T10:00:00Z' };
    expect(words({ last_deploy })).toMatch(/Healthy .* Failed/);
    expect(words({ status: 'failed', last_deploy }).match(/Failed/g)).toHaveLength(1);
});

test('a blank service says what it lacks, and claims no deploy', () => {
    const text = words({ blank: true, status: 'new', address: null, last_deploy: null });
    expect(text).toContain('No Compose file yet');
    expect(text).not.toContain('Last deploy');
});

test('a machine is left out under a header that names it', () => {
    expect(words({}, { showMachine: false })).not.toContain(' nas ');
});

test('what was just asked of it stands in place of its status', () => {
    const text = words({}, { pending: 'stopping' });
    expect(text).toContain('Stopping');
    expect(text).not.toContain('Healthy');
});

test('services are put under their machines only where that fills the grid', () => {
    expect(isGathered(9, 1)).toBe(false);
    expect(isGathered(3, 3)).toBe(false);
    expect(isGathered(6, 3)).toBe(true);
});
