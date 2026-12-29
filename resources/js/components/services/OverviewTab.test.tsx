import { renderToStaticMarkup } from 'react-dom/server';
import type { ComponentProps } from 'react';
import { beforeEach, expect, test, vi } from 'vite-plus/test';

import { DatabaseCard } from '@/components/services/DatabasesBlock';
import type { DetectedDatabase } from '@/components/services/DatabasesBlock';
import OverviewTab, { volumeColumns, volumeGroupings, volumeOrder } from '@/components/services/OverviewTab';
import VolumeCard from '@/components/services/VolumeCard';
import { arrange } from '@/lib/list';
import type { ServiceVolume } from '@/lib/serviceVolumes';
import type { ProjectService, ServiceContainer } from '@/types';
import type { LatestDeployment } from '@/types/history';

vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { on: () => () => {} },
    usePage: () => ({ props: {}, url: '/services/shop' }),
    usePoll: () => ({ start: () => {}, stop: () => {} }),
}));

beforeEach(() => {
    const location = { search: '', pathname: '/services/shop', href: 'http://hub/services/shop', origin: 'http://hub' };
    vi.stubGlobal('window', {
        location,
        localStorage: { getItem: () => null },
        matchMedia: () => ({ matches: false }),
    });
    vi.stubGlobal('location', location);
    vi.stubGlobal('document', { documentElement: {} });
    vi.stubGlobal('getComputedStyle', () => ({ fontSize: '16px' }));
    vi.stubGlobal('localStorage', { getItem: () => null });
});

const words = (markup: string) =>
    markup
        .replaceAll('<wbr/>', '')
        .replaceAll(/<[^>]*>/g, ' ')
        .replaceAll('&#x27;', "'")
        .replaceAll(/\s+/g, ' ');

const volume = (source: string, kind: ServiceVolume['kind'], declared = true): ServiceVolume => ({
    source,
    name: source,
    kind,
    declared,
    users: [],
});

test('volumes are listed by kind, the service’s own first and host paths last', () => {
    const rows = [
        volume('/srv/media', 'bind'),
        volume('shared', 'external'),
        volume('ab12', 'unnamed'),
        volume('uploads', 'named'),
        volume('data', 'named'),
    ];
    const query = { q: '', filters: {}, ...volumeOrder, group: null, page: 1, size: 10 as const };
    const sorted = arrange(rows, { fields: volumeColumns, groupings: volumeGroupings }, query);
    expect(sorted.lines.map((line) => 'row' in line && line.row.source)).toEqual([
        'data',
        'uploads',
        'ab12',
        'shared',
        '/srv/media',
    ]);

    const { groups } = arrange(
        rows,
        { fields: volumeColumns, groupings: volumeGroupings },
        { ...query, group: 'kind' },
    );
    expect(groups.map(({ label }) => label)).toEqual(['Named', 'Unnamed', 'Shared with other services', 'Host path']);
});

test('a volume is only said to be backed up when a backup has somewhere to go', () => {
    const card = (row: ServiceVolume, props: Partial<ComponentProps<typeof VolumeCard>> = {}) =>
        words(
            renderToStaticMarkup(
                <VolumeCard volume={row} backups="on" fileRead href={null} logs={String} actions={null} {...props} />,
            ),
        );
    const data = volume('data', 'named');

    expect(card(data)).toContain('Backed up with the service');
    expect(card(data, { backups: 'off' })).toContain('Backups of this service are off');
    expect(card(data, { backups: 'nowhere' })).toContain('Backups have nowhere to go');
    expect(card({ ...data, declared: false })).toContain('Not in the saved Compose file any more');
    expect(card({ ...data, declared: false }, { fileRead: false })).toContain("The Compose file can't be read");
});

test('a database says what a backup really does for it', () => {
    const card = (backup: DetectedDatabase['backup'], backups: 'on' | 'off' | 'nowhere') => {
        const display = { name: null, icon: null };
        const row = { service: 'cache', engine: 'Valkey', brand: 'valkey', display, image: 'valkey:9', container: 'c' };
        return words(
            renderToStaticMarkup(
                <DatabaseCard row={{ ...row, dump: false, database: null, backup }} backups={backups} actions={null} />,
            ),
        );
    };

    expect(card('volume', 'on')).toContain('Copied with its volume');
    expect(card('none', 'on')).toContain('Its data is not backed up');
    expect(card('none', 'nowhere')).toContain('Its data is not backed up');
    expect(card('volume', 'nowhere')).toContain('Backups have nowhere to go');
    expect(card('none', 'off')).toContain('Backups of this service are off');
});

const shop = { uuid: 'shop', name: 'Shop', app_name: 'shop-ab12cd', status: 'running' } as ProjectService;
const web: ServiceContainer = {
    name: 'shop-ab12cd-web',
    service: 'web',
    display: { name: null, icon: null },
    image: 'shop',
    status: 'running',
    status_detail: null,
    reason: null,
    has_check: false,
    started: null,
    ports: [],
    volumes: [{ name: 'shop-ab12cd_data', target: '/data', unnamed: false }],
};
const overview = (props: Partial<ComponentProps<typeof OverviewTab>>) =>
    words(
        renderToStaticMarkup(
            <OverviewTab
                service={shop}
                machine="nas"
                target="local"
                latest={null}
                stack={{ volumes: [], warnings: [], ports: [], error: null, apps: [], displays: {} }}
                updates={{}}
                undeployed={[]}
                detected={[]}
                backups="on"
                latestBackup={null}
                hasStorage
                unanswered={false}
                deploying={false}
                busy={false}
                onDeployments={() => {}}
                onCompose={() => {}}
                {...props}
            />,
        ),
    );

test('an unreadable Compose file is said, and nothing is claimed about the data', () => {
    const stack = { volumes: [], warnings: [], ports: [], error: 'invalid compose file', apps: [], displays: {} };
    const unread = overview({ stack, containers: { list: [], error: 'timed out' } });
    expect(unread).toContain('Could not read the Compose file');
    expect(unread).toContain('Open Compose');
    expect(unread).not.toContain('keeps no data');

    const read = overview({ stack, containers: { list: [web], error: null } });
    expect(read).toContain('Could not read the Compose file');
    expect(read).not.toContain('any more');
});

test('a service only keeps no data once its containers were asked too', () => {
    expect(overview({ containers: { list: [], error: null } })).toContain('This service keeps no data.');
    expect(overview({ containers: { list: [], error: 'timed out' } })).toContain(
        'The Compose file declares no volumes.',
    );
});

test('a first deploy under way does not ask for a deploy', () => {
    const containers = { list: [], error: null };
    expect(overview({ containers })).toContain('Deploy to create and start them.');
    const during = overview({ containers, deploying: true });
    expect(during).toContain('They appear here when it succeeds.');
    expect(during).not.toContain('Deploy to create');
});

test('a hub that did not answer is said beside what it said before', () => {
    const lost = overview({ unanswered: true });
    expect(lost).toContain('Could not read the containers on nas. The hub did not answer. Ask again');
    expect(overview({ unanswered: true, containers: { list: [web], error: null } })).toContain('shop-ab12cd-web');
});

test('a failed last deployment says why in its card', () => {
    const latest = {
        uuid: 'd1',
        action: 'deploy',
        status: 'failed',
        trigger: 'manual',
        images: [],
        reason: 'web is unhealthy after 90 s. The version before it runs again.',
        created_at: '2026-12-28T10:00:00Z',
        finished_at: '2026-12-28T10:02:00Z',
    } as unknown as LatestDeployment;

    expect(overview({ latest })).toMatch(/Failed.*web is unhealthy after 90 s\. The version before it runs again\./);
});

test('a newer image is said on its card, and only there', () => {
    const answered = { containers: { list: [web], error: null } };
    const standing = {
        state: 'available' as const,
        image: 'shop:1.2.3',
        version: '1.2.4',
        detail: null,
        held_back: false,
        blocked: false,
        loses: null,
        checked_at: '2026-12-28T04:05:00Z',
    };
    const newer = overview({ ...answered, updates: { web: standing } });
    expect(newer).toContain('Update available: 1.2.4');
    expect(newer).toContain('Check for updates');

    const current = overview({ ...answered, updates: { web: { ...standing, state: 'current', version: null } } });
    expect(current).not.toContain('Update available');
    expect(overview(answered)).not.toContain('Check for updates');
});
