import type { ComponentProps, ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test, vi } from 'vite-plus/test';

import ServiceShow from '@/pages/Services/Show';

vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    Form: () => null,
    router: { on: () => () => {} },
    usePage: () => ({ props: {}, url: '/services/shop' }),
    usePoll: () => ({ start: () => {}, stop: () => {} }),
}));
vi.mock('@/layouts/AppLayout', () => ({ default: ({ children }: { children: ReactNode }) => children }));
vi.mock('@/components/services/ComposeTab', () => ({ default: () => null }));

function open(search: string, props: Partial<ComponentProps<typeof ServiceShow>> = {}) {
    const location = { search, pathname: '/services/shop', href: `http://hub/services/shop${search}` };
    vi.stubGlobal('window', {
        location,
        localStorage: { getItem: () => null },
        matchMedia: () => ({ matches: false }),
    });
    vi.stubGlobal('localStorage', { getItem: () => null });
    vi.stubGlobal('document', { documentElement: {} });
    vi.stubGlobal('getComputedStyle', () => ({ fontSize: '16px' }));

    const page = {
        service: { uuid: 'shop', name: 'Shop', app_name: 'shop-ab12cd', status: 'running', compose: '' },
        compose_version: '',
        env: '',
        env_opened: '',
        project: { uuid: 'lab', name: 'Lab' },
        server: null,
        this_machine: { name: 'Hub', icon: null, color: null },
        stack: { volumes: [], warnings: [], error: null, apps: [], displays: {} },
        detected: [],
        engines: [],
        activity: { deploying: false, backing_up: false, finishing: false, waits_for: null },
        latest_deployment: null,
        backup_plan: { enabled: true },
        destinations: [],
        domains: [],
        ...props,
    } as unknown as ComponentProps<typeof ServiceShow>;

    return renderToStaticMarkup(<ServiceShow {...page} />);
}
const tabs = (markup: string) =>
    [...markup.matchAll(/<button[^>]*role="tab"[^>]*>(.*?)<\/button>/g)].map(([tab, label]) => ({
        label: label.replaceAll(/<[^>]*>/g, ''),
        open: tab.includes('aria-selected="true"'),
    }));

test('Deployments comes after Compose, and an address of the old Databases tab opens the Overview', () => {
    const shown = tabs(open('?tab=databases'));
    expect(shown.map(({ label }) => label)).toEqual(['Overview', 'Compose', 'Deployments', 'Domains', 'Backups']);
    expect(shown.filter((tab) => tab.open).map(({ label }) => label)).toEqual(['Overview']);
});

test('the machine goes by its name, and backups without a destination are not called backups', () => {
    const volumes = [{ service: 'web', kind: 'named' as const, source: 'shop-ab12cd_data', target: '/data' }];
    const page = open('', {
        stack: { volumes, warnings: [], error: null, apps: [], displays: {} },
        containers: { list: [], error: 'timed out' },
    });
    expect(page).toContain('Could not read the containers on Hub.');
    expect(page).toContain('Backups have nowhere to go');
    expect(page).not.toContain('Backed up with the service');
});
