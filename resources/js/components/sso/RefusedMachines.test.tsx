import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';

import RefusedMachines from '@/components/sso/RefusedMachines';
import type { SetupHost } from '@/types/sso';

const machine = (name: string, problem: string | null): SetupHost => ({
    key: name,
    server: name,
    name,
    local: false,
    status: 'ready',
    icon: null,
    color: null,
    problem,
    note: null,
});

describe('RefusedMachines', () => {
    it('says a problem once, whatever the number of machines that have it', () => {
        const hosts = [
            machine('fit', null),
            ...Array.from({ length: 14 }, (_, index) => machine(`box${index}`, 'No names.')),
            machine('nas', 'No WireGuard.'),
        ];
        const html = renderToStaticMarkup(<RefusedMachines hosts={hosts} linked />);

        expect(html.split('No names.')).toHaveLength(2);
        expect(html).toContain('href="/servers/box13"');
        expect(html.indexOf('box13')).toBeLessThan(html.indexOf('No names.'));
        expect(html.indexOf('No WireGuard.')).toBeGreaterThan(html.indexOf('/servers/nas'));
        expect(html).not.toContain('/servers/fit');
    });

    it('leads nowhere from a form and is gone when every machine fits', () => {
        expect(renderToStaticMarkup(<RefusedMachines hosts={[machine('nas', 'No.')]} />)).not.toContain('href');
        expect(renderToStaticMarkup(<RefusedMachines hosts={[machine('nas', null)]} />)).toBe('');
    });
});
