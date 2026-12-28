import { expect, test } from 'vite-plus/test';

import { volumesOf } from '@/lib/serviceVolumes';
import type { ServiceContainer, Volume } from '@/types';

const display = { name: null, icon: null };
const container = (service: string, volumes: ServiceContainer['volumes']): ServiceContainer => ({
    name: `shop-ab12cd-${service}`,
    service,
    display,
    image: 'shop',
    status: 'running',
    status_detail: null,
    reason: null,
    has_check: false,
    started: null,
    ports: [],
    volumes,
});
const uploads = (service: string): Volume => ({
    service,
    kind: 'named',
    source: 'shop-ab12cd_uploads',
    target: `/${service}`,
});
const displays = { web: { name: 'Storefront', icon: 'cart' }, worker: display };

test('a volume two containers share is one card that names both', () => {
    const volumes = volumesOf('shop-ab12cd', [uploads('web'), uploads('worker')], displays, [
        container('web', [{ name: 'shop-ab12cd_uploads', target: '/web', unnamed: false }]),
    ]);

    expect(volumes).toEqual([
        {
            source: 'shop-ab12cd_uploads',
            name: 'uploads',
            kind: 'named',
            declared: true,
            users: [
                { service: 'web', display: displays.web, target: '/web', container: 'shop-ab12cd-web', found: true },
                { service: 'worker', display, target: '/worker', container: 'shop-ab12cd-worker', found: false },
            ],
        },
    ]);
});

test('the container that serves is found by its own name before a stopped old one', () => {
    const next = { ...container('web', []), name: 'next.shop-ab12cd-web' };
    const user = (containers: ServiceContainer[]) =>
        volumesOf('shop-ab12cd', [uploads('web')], displays, containers)[0].users;

    expect(user([next])).toMatchObject([{ container: 'next.shop-ab12cd-web', found: true }]);
    // An engine that refused to remove the old one after the switch still has it, stopped.
    const stopped = { ...container('web', []), status: 'stopped' };
    expect(user([stopped, next])).toMatchObject([{ container: 'next.shop-ab12cd-web', found: true }]);
    expect(user([stopped])).toMatchObject([{ container: 'shop-ab12cd-web', found: true }]);
});

test('what only a container knows of is listed too, and marked as not in the file', () => {
    const unnamed = 'ab'.repeat(32);
    const volumes = volumesOf('shop-ab12cd', [uploads('web')], displays, [
        container('web', [
            { name: unnamed, target: '/cache', unnamed: true },
            { name: 'shop-ab12cd_old', target: '/old', unnamed: false },
            { name: 'media', target: '/media', unnamed: false },
        ]),
    ]);

    expect(volumes.map(({ name, kind, declared }) => [name, kind, declared])).toEqual([
        ['uploads', 'named', true],
        [unnamed, 'unnamed', false],
        ['old', 'named', false],
        ['media', 'external', false],
    ]);
});
