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

test('a refusal hides the finding until something is typed', () => {
    const onChange = vi.fn();
    const draw = stage(() =>
        PublicPortField({ value: '5432', onChange, finding, error: 'Port 5432 is already served.' }),
    );
    const parts = () => elementsIn(draw());
    const alert = () => parts().find(({ props }) => props.role === 'alert');
    const status = () => parts().find(({ props }) => props.role === 'status')!.props.children;
    const line = () => parts().find(({ type }) => type === PortFindingLine);
    const input = () => parts().find(({ type }) => type === 'input')!.props;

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
    let props = { value: '', onChange: vi.fn(), finding: null as PortFinding | null, asked: 'port=1883' };
    const draw = stage(() => PublicPortField({ ...props, error: 'This proxy already uses that port.' }));
    const alert = () => elementsIn(draw()).find(({ props }) => props.role === 'alert');

    // The first drawing is the dialog's own, before anything was sent.
    draw();
    props = { ...props, asked: 'port=8084', finding };
    expect(alert()).toBeUndefined();
    expect(elementsIn(draw()).some(({ type }) => type === PortFindingLine)).toBe(true);
});

test('a refusal of a typed port stays while the service port changes', () => {
    let props = { value: '5432', onChange: vi.fn(), finding: null, asked: 'port=1883' };
    const draw = stage(() => PublicPortField({ ...props, error: 'This proxy already uses that port.' }));
    draw();
    props = { ...props, asked: 'port=8084' };
    expect(elementsIn(draw()).some(({ props }) => props.role === 'alert')).toBe(true);
});
