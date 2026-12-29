import type { ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test, vi } from 'vite-plus/test';

import ProjectDialog from '@/components/projects/ProjectDialog';
import { PanelShell } from '@/layouts/AppLayout';
import { pages } from '@/lib/search';
import AppsIndex from '@/pages/Apps/Index';

vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    Link: 'a',
    Form: () => null,
    router: { on: () => () => {} },
    usePage: () => ({
        url: '/apps',
        flash: {},
        props: {
            auth: null,
            appearance: { theme: 'dark', background: null, panelName: null, favicon: null },
            appName: 'Hub',
            unlockedUntil: 100,
            now: 0,
            apps: [],
        },
    }),
    usePoll: () => ({ start: () => {}, stop: () => {} }),
}));
vi.mock('@/components/ui/list/DataList', () => ({ default: () => null }));
vi.mock('@/components/ui/Dialog', () => ({
    default: ({ description }: { description?: ReactNode }) => description,
}));

/** What each element that matches says, without the markup inside it. */
const said = (html: string, element: RegExp) =>
    [...html.matchAll(element)].map(([, inside]) => inside.replace(/<[^>]*>/g, '').trim());

test('the sidebar, the breadcrumb, the heading and the search call the catalog the same', () => {
    const html = renderToStaticMarkup(
        <PanelShell>
            <AppsIndex catalog={[]} proxies={[]} username="egor" />
        </PanelShell>,
    );
    const name = 'Supported services';

    expect(said(html, /<a [^>]*href="\/apps"[^>]*>(.*?)<\/a>/gs)).toEqual([name]);
    expect(said(html, /<nav aria-label="Breadcrumb".*?<li[^>]*>(.*?)<\/li>/gs)).toEqual([name]);
    expect(said(html, /<h1[^>]*>(.*?)<\/h1>/gs)).toEqual([name]);
    expect(pages.find(({ href }) => href === '/apps')?.title).toBe(name);
});

test('the dialog says what renaming the project of installed apps does', () => {
    const edited = (name: string) =>
        renderToStaticMarkup(
            <ProjectDialog
                project={{ uuid: 'p', name, tags: [], summary: null, icon: null, color: null }}
                known={[]}
                onClose={() => {}}
            />,
        );

    expect(edited('Installed apps')).toContain('the next install creates a new one');
    // Nothing is installed into one of the old name any more.
    expect(edited('Apps')).toBe('');
});
