import type { ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test, vi } from 'vite-plus/test';

import {
    DeploymentsWidget,
    OverviewWidget,
    ServersWidget,
    StatusWidget,
    troubleOf,
    troublesOf,
} from '@/components/home/widgets';
import type { RecentDeployment, ServerRow } from '@/components/home/widgets';
import StatusCounts from '@/components/ui/StatusCounts';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<object>()),
    Link: 'a',
    usePage: () => ({ props: {}, url: '/' }),
}));

// Which rows fit needs a browser to measure them; `rowsToShow` has tests of its own. Here: what it is told.
vi.mock('@/components/home/WholeRows', () => ({
    default: ({ troubles, children }: { troubles: (string | null)[]; children: ReactNode }) => (
        <div data-troubles={troubles.map((status) => status ?? 'fine').join()}>{children}</div>
    ),
}));

const words = (markup: string) => markup.replaceAll(/<[^>]*>/g, ' ').replaceAll(/\s+/g, ' ');
const statuses = ['running', 'failed', 'stopped', 'missing', 'running', 'partial', 'new', 'deploying'];

test('Home counts services with the words of a project’s card', () => {
    const card = renderToStaticMarkup(<StatusCounts services={statuses.map((status) => ({ status }))} />);
    const counted = words(card).trim();
    expect(counted).toMatch(/^2 healthy 1 failed 1 down/);
    expect(words(renderToStaticMarkup(<StatusWidget overview={{ statuses }} />))).toContain(counted);
    expect(words(renderToStaticMarkup(<StatusWidget overview={{ statuses: [] }} />))).toContain('No services yet');
});

test('the overview names what needs attention, in the singular for one', () => {
    const some = renderToStaticMarkup(<OverviewWidget overview={{ statuses }} />);
    expect(words(some)).toContain('3 Need attention');
    expect(some).toContain('title="1 failed, 1 down, 1 partly down"');
    expect(words(renderToStaticMarkup(<OverviewWidget overview={{ statuses: ['down'] }} />))).toContain(
        '1 Needs attention',
    );
});

test('a server asks for a look by its status or its disk', () => {
    const server = (status: string, disk: number | null = null) => troubleOf({ status, disk } as ServerRow);
    expect([server('ready'), server('new'), server('ready', 40)]).toEqual([null, null, null]);
    expect([server('needs-attention'), server('unreachable'), server('ready', 97)]).toEqual([
        'needs-attention',
        'unreachable',
        'needs-attention',
    ]);
});

test('a deployment that failed asks for a look until its service had a good one', () => {
    const run = (uuid: string, status: string, action = 'deploy') =>
        ({ status, action, service: { uuid } }) as RecentDeployment;
    expect(
        troublesOf([
            run('a', 'succeeded'),
            run('b', 'succeeded', 'stop'),
            run('a', 'failed'),
            run('b', 'failed'),
            run('c', 'cancelled'),
        ]),
    ).toEqual([null, null, null, 'failed', null]);
});

test('the widgets say which of their rows must not be folded away, in the order they stand in', () => {
    const server = (name: string, status: string, disk: number | null = null) =>
        ({ uuid: name, name, status, disk, host: null, icon: null, color: null, createdAt: '' }) as ServerRow;
    const servers = [server('c', 'unreachable'), server('a', 'ready'), server('b', 'ready', 97)];
    expect(
        renderToStaticMarkup(<ServersWidget servers={servers} sort="name" order={[]} addresses={false} />),
    ).toContain('data-troubles="fine,needs-attention,unreachable"');

    const run = (id: number, status: string) =>
        ({
            id,
            status,
            action: 'deploy',
            created_at: '2026-12-28T03:00:00Z',
            service: { uuid: `${id}`, name: 'blog', project: null, icon: null, color: null },
        }) as RecentDeployment;
    expect(renderToStaticMarkup(<DeploymentsWidget deployments={[run(2, 'succeeded'), run(1, 'failed')]} />)).toContain(
        'data-troubles="fine,failed"',
    );
});
