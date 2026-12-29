import { expect, test, vi } from 'vite-plus/test';

import PortFindingLine from '@/components/network/PortFindingLine';
import PublicPortField from '@/components/network/PublicPortField';
import { elementsIn, stage } from '@/test/stage';
import type { PortFinding } from '@/types/ports';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/test/stage')).hooks,
}));

const finding: PortFinding = {
    severity: 'error',
    service: null,
    other: null,
    line: null,
    block_line: null,
    port: 5432,
    message: 'Port 5432 on home belongs to the database main.',
};

const about = { place: ' tcp db.lan', leads_to: '1883' };
const REFUSED = 'This proxy already uses that port.';

/** The field once a save was refused, with what a test changes after that. */
function refused(value: string) {
    let props: Parameters<typeof PublicPortField>[0] = { value, onChange: vi.fn(), finding: null, about };
    const draw = stage(() => PublicPortField(props));
    const parts = () => elementsIn(draw());
    parts();
    props = { ...props, error: REFUSED };
    expect(parts().find(({ props }) => props.role === 'alert')?.props.children).toBe(REFUSED);

    return (change: Partial<typeof about>) => {
        props = { ...props, about: { ...about, ...change }, finding };
        const after = parts();
        const isRefused = after.some(({ props }) => props.role === 'alert');
        expect(after.some(({ type }) => type === PortFindingLine)).toBe(!isRefused);
        return isRefused;
    };
}

test('a refusal hides the finding until something is typed', () => {
    const onChange = vi.fn();
    let error: string | undefined;
    const draw = stage(() => PublicPortField({ value: '5432', onChange, finding, about, error }));
    const parts = () => elementsIn(draw());
    const alert = () => parts().find(({ props }) => props.role === 'alert');
    const status = () => parts().find(({ props }) => props.role === 'status')!.props.children;
    const line = () => parts().find(({ type }) => type === PortFindingLine);
    const input = () => parts().find(({ type }) => type === 'input')!.props;

    // The first drawing is the dialog's own, before anything was sent.
    expect(alert()).toBeUndefined();
    error = 'Port 5432 is already served.';
    expect(alert()?.props.children).toBe('Port 5432 is already served.');
    expect(line()).toBeUndefined();
    expect(status()).toBe('');

    input().onChange({ target: { value: '5433' } });
    expect(onChange).toHaveBeenCalledWith('5433');
    expect(alert()).toBeUndefined();
    expect(line()?.props.finding).toBe(finding);
    expect(status()).toBe(finding.message);
    // Marked once it is left, not while a digit is still to come.
    expect(input()['aria-invalid']).toBeUndefined();
    input().onBlur();
    expect(input()['aria-invalid']).toBe(true);
});

test('a refusal of an empty port goes once what it stood for changes', () => {
    expect(refused('')({})).toBe(true);
    expect(refused('')({ leads_to: '8084' })).toBe(false);
    expect(refused('')({ place: ' udp db.lan' })).toBe(false);
});

test('a refusal of a typed port stays while the service port changes, and goes with the proxy or the type', () => {
    expect(refused('5432')({ leads_to: '8084' })).toBe(true);
    expect(refused('5432')({ place: 'p2 tcp db.lan' })).toBe(false);
});

test('one line stands under the field from the start', () => {
    const parts = elementsIn(stage(() => PublicPortField({ value: '', onChange: vi.fn(), finding: null, about }))());
    const line = parts.find(({ props }) => props.children === 'The port the proxy opens.')!;
    expect(line.props.id).toBe(parts.find(({ type }) => type === 'input')!.props['aria-describedby']);
});
