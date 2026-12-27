import { expect, test } from 'vite-plus/test';

import { drawableIcon, parseIcon } from '@/lib/entityIcon';

import cases from '../../../tests/fixtures/icons.json';

test.each(cases)('$value is allowed $allowed, as the hub says', ({ value, allowed }) => {
    const icon = parseIcon(value);
    const file = icon?.kind === 'repo' || icon?.kind === 'container';

    expect(icon === null ? 'never' : file ? 'files' : 'everywhere').toBe(allowed);
});

test('an icon says what to draw', () => {
    expect(parseIcon('servers')).toEqual({ kind: 'hub', name: 'servers' });
    expect(parseIcon('brand:redis')).toEqual({ kind: 'brand', name: 'redis' });
    expect(parseIcon('repo:assets/icon.png')).toEqual({ kind: 'repo', path: 'assets/icon.png' });
    expect(parseIcon('container:/data/icon.png')).toEqual({ kind: 'container', path: '/data/icon.png' });
});

test("a bare name is the hub's icon where it has one, else a product's logo", () => {
    expect(drawableIcon('servers')).toEqual({ kind: 'hub', name: 'servers' });
    expect(drawableIcon('localDns')).toEqual({ kind: 'hub', name: 'localDns' });
    for (const value of ['grafana', 'Grafana']) expect(drawableIcon(value)).toEqual({ kind: 'brand', name: 'grafana' });
});

test("Homepage's names are tried as brands, and a file waits until the hub has it", () => {
    for (const value of ['grafana.png', 'si-grafana', 'mdi-grafana', 'Grafana.SVG']) {
        expect(drawableIcon(value)).toEqual({ kind: 'brand', name: 'grafana' });
    }
    const stored = '/container-icons/0194/web?v=1a2b3c4d';
    expect(drawableIcon(stored)).toEqual({ kind: 'image', src: stored });
    for (const value of [null, undefined, '', 'repo:icon.png', '/icons/mine.png', 'javascript:alert(1)']) {
        expect(drawableIcon(value)).toBeNull();
    }
});
