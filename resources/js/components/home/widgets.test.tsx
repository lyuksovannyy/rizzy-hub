import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test, vi } from 'vite-plus/test';

import { OverviewWidget, StatusWidget } from '@/components/home/widgets';
import StatusCounts from '@/components/ui/StatusCounts';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<object>()),
    Link: 'a',
    usePage: () => ({ props: {}, url: '/' }),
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
