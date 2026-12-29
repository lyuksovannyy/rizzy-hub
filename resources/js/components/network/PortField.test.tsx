import { renderToStaticMarkup } from 'react-dom/server';
import { beforeEach, expect, test, vi } from 'vite-plus/test';

import PortField from '@/components/network/PortField';
import PortFindingLine from '@/components/network/PortFindingLine';
import { Autocomplete } from '@/components/ui/base/autocomplete';
import { elementsIn, stage } from '@/test/stage';
import type { PortFinding } from '@/types/ports';

const staged = vi.hoisted(() => ({ on: false }));
vi.mock('react', async (original) => {
    const real = await original<Record<string, unknown>>();
    const { hooks } = await import('@/test/stage');
    const either = Object.entries(hooks).map(([name, hook]) => [
        name,
        (...given: never[]) => ((staged.on ? hook : real[name]) as (...given: never[]) => unknown)(...given),
    ]);
    return { ...real, ...Object.fromEntries(either) };
});
beforeEach(() => {
    staged.on = false;
});

const taken: PortFinding = {
    severity: 'error',
    service: null,
    other: null,
    line: null,
    block_line: null,
    port: 80,
    message: 'Port 80 on home belongs to the proxy.',
};
type Props = Parameters<typeof PortField>[0];
const field = (props: Partial<Props> = {}) => ({
    value: '80',
    onChange: () => {},
    ports: [],
    isRead: true,
    protocol: 'http' as const,
    finding: null,
    isChecked: false,
    ...props,
});
const drawn = (props?: Partial<Props>) => renderToStaticMarkup(<PortField {...field(props)} />);
/** What stands under the field, without what is only read out. */
const lines = (html: string) =>
    [...html.matchAll(/<p (?!role="status")[^>]*>(.*?)<\/p>/g)].map(([, line]) => line.replace(/<[^>]+>/g, ''));

test('one line stands under the field', () => {
    const ports = ['8080:80'];
    expect(lines(drawn({ value: '8080:81', ports, finding: taken }))).toEqual(['The Compose file publishes 8080:80.']);
    expect(lines(drawn({ value: '8080:81', ports, error: 'No.' }))).toEqual(['No.']);
    expect(lines(drawn({ finding: taken }))).toEqual([taken.message]);
    expect(lines(drawn({ value: '' }))).toEqual([expect.stringContaining('One number means both.')]);
});

test('a taken port hides the advice to publish it', () => {
    expect(drawn()).toContain('under ports and deploy');
    expect(drawn({ finding: taken })).not.toContain('under ports and deploy');
});

test('the refusal of a save is not said twice', () => {
    expect(drawn({ finding: taken }).split(taken.message)).toHaveLength(3);
    const refused = drawn({ finding: taken, error: taken.message });
    expect(refused.split(taken.message)).toHaveLength(2);
    expect(refused).toContain('<p role="status" class="sr-only"></p>');
});

test('an error marks the field once it is left', () => {
    staged.on = true;
    let finding = taken;
    const draw = stage(() => PortField(field({ finding })));
    const input = () => elementsIn(draw()).find(({ type }) => type === Autocomplete)!.props;

    expect(input()['aria-invalid']).toBe(true);
    input().onChange('80');
    expect(input()['aria-invalid']).toBeUndefined();
    input().onBlur();
    expect(input()['aria-invalid']).toBe(true);
    finding = { ...taken, severity: 'warning' };
    expect(input()['aria-invalid']).toBeUndefined();
});

test('the open list repeats the line it covers, and goes once it has nothing to add', () => {
    staged.on = true;
    let props = field({ value: '', ports: ['8084:3001'] });
    const draw = stage(() => PortField({ ...props, onChange: (value) => (props = { ...props, value }) }));
    const input = () => elementsIn(draw()).find(({ type }) => type === Autocomplete)!.props;
    const offered = () => input().options.map(({ key }: { key: string }) => key);
    const type = (value: string) => {
        input().onOpenChange(true);
        input().onChange(value);
    };

    type('80');
    props = { ...props, finding: taken };
    expect(offered()).toEqual(['8084:3001']);
    expect(input().notice.props.finding).toBe(taken);

    type('8085');
    expect(offered()).toEqual([]);
    type('8084:3001');
    expect(offered()).toEqual([]);
    // Opened by its button it offers everything again.
    input().onOpenChange(true);
    expect(offered()).toEqual(['8084:3001']);

    props = { ...props, value: '8084:1', finding: null };
    expect(input().notice).toBe('The Compose file publishes 8084:3001.');
});

test('the advice to publish a port waits for the hub, or until the field is left', () => {
    staged.on = true;
    let props = field({ value: '' });
    const draw = stage(() => PortField({ ...props, onChange: (value) => (props = { ...props, value }) }));
    const input = () => elementsIn(draw()).find(({ type }) => type === Autocomplete)!.props;

    for (const digits of ['8', '80', '808', '8086']) {
        input().onChange(digits);
        expect(input().notice).toBeFalsy();
    }
    props = { ...props, isChecked: true };
    expect(input().notice).toContain('Add "8086:8086" under ports and deploy.');
    props = { ...props, isChecked: false };
    expect(input().notice).toBeFalsy();
    input().onBlur();
    expect(input().notice).toContain('Add "8086:8086" under ports and deploy.');
});

test('a taken port names the one the service has', () => {
    const ports = ['8085:80', '53:53/udp'];
    const said = drawn({ value: '8086', ports, finding: taken });
    expect(lines(said)).toEqual([`${taken.message} This service publishes 8085:80.`]);
    expect(said).toContain(`<p role="status" class="sr-only">${taken.message} This service publishes 8085:80.</p>`);
    // The refusal of a save takes the place of that line.
    expect(lines(drawn({ value: '8086', ports, error: taken.message }))).toEqual(lines(said));
    expect(lines(drawn({ value: '8085', ports, error: taken.message }))).toEqual([taken.message]);
    expect(lines(drawn({ value: 'x', ports, error: 'No.' }))).toEqual(['No.']);
    // Not where it is that very port, where it publishes none of the type, or as an answer to a doubt.
    expect(drawn({ value: '8085', ports, finding: taken })).not.toContain('This service');
    expect(drawn({ value: '8086', ports: [], finding: taken })).not.toContain('This service');
    expect(drawn({ value: '8086', ports, finding: { ...taken, severity: 'warning' } })).not.toContain('This service');
});

test('a warning is read out as one', () => {
    const warned = drawn({ finding: { ...taken, severity: 'warning' } });
    expect(warned).toContain(`<p role="status" class="sr-only">Warning: ${taken.message}</p>`);
});

test('a refusal goes with the type it was about', () => {
    staged.on = true;
    let props = field();
    const draw = stage(() => PortField(props));
    const alert = () => elementsIn(draw()).find(({ props }) => props.role === 'alert');
    draw();
    props = { ...props, error: 'Port 80 on home belongs to Blog.' };
    expect(alert()).toBeDefined();
    props = { ...props, protocol: 'udp', finding: taken };
    expect(alert()).toBeUndefined();
    expect(elementsIn(draw()).find(({ type }) => type === PortFindingLine)?.props.finding).toBe(taken);
});
