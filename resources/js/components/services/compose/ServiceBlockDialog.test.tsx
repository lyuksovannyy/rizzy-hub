import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';

import LiveEditor from '@/components/services/compose/LiveEditor';
import PortFindings from '@/components/services/compose/PortFindings';
import ServiceBlockDialog, { CheckExample } from '@/components/services/compose/ServiceBlockDialog';
import Button from '@/components/ui/Button';
import { Autocomplete } from '@/components/ui/base/autocomplete';
import { postJson } from '@/lib/http';
import { elementsIn, stage } from '@/test/stage';
import type { ComposeBlock } from '@/types/compose';
import type { PortFinding } from '@/types/ports';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/test/stage')).hooks,
}));
vi.mock('@/lib/http', () => ({ postJson: vi.fn(), getJson: vi.fn() }));

const free = 'web:\n  image: nginx:1.27\n  ports: ["8085:80"]\n';
const taken = free.replace('8085', '80');
const block: ComposeBlock = {
    service: 'web',
    image: 'nginx:1.27',
    version: '1.27',
    built: false,
    display: { name: null, icon: null },
    icon: null,
    engine: null,
    update: 'off',
    ports: [],
    volumes: [],
    check: 'in_file',
    check_example: null,
    text: free,
    version_reason: null,
    update_reason: null,
    reason: null,
};
const finding: PortFinding = {
    severity: 'error',
    service: 'web',
    other: null,
    line: 4,
    block_line: 3,
    port: 80,
    message: 'Port 80 on home belongs to the proxy.',
};
/** Said of the other service, which publishes it too. */
const twice: PortFinding = { ...finding, service: 'api', other: 'web', block_line: 9 };

beforeEach(() => {
    vi.useFakeTimers();
    vi.mocked(postJson)
        .mockReset()
        .mockImplementation(async (_, sent) => {
            const step = sent as { compose: string; change: string; block?: string; version?: string };
            const compose = step.block ?? step.compose;
            const error =
                step.version?.includes(' ') || compose.includes('broken') ? 'That is not something to deploy.' : null;
            const ports = compose.includes('"80:') ? [finding] : [];
            return { compose, env: '', blocks: [{ ...block, text: compose }], warnings: [], ports, error, note: null };
        });
});
afterEach(() => vi.useRealTimers());

function dialog(ports: PortFinding[] = [], opened = block) {
    const draw = stage(() =>
        ServiceBlockDialog({
            service: 'blog',
            block: opened,
            blocks: [opened],
            ports,
            compose: free,
            texts: { compose: free, env: '' },
            onClose: () => {},
            onDone: () => {},
        }),
    );
    // oxlint-disable-next-line typescript/no-explicit-any
    const propsOf = (type: any) => elementsIn(draw()).find((element) => element.type === type)!.props;
    propsOf(LiveEditor);
    const said = () => propsOf(PortFindings).findings.map(({ port }: PortFinding) => port);
    return {
        said,
        parts: () => elementsIn(draw()),
        versionField: () => propsOf(Autocomplete),
        marks: () => propsOf(LiveEditor).marks,
        type: (text: string) => {
            propsOf(LiveEditor).onChange(text);
            return said();
        },
        version: (version: string) => {
            propsOf(Autocomplete).onChange(version);
            return said();
        },
        wait: async (time: number) => {
            await vi.advanceTimersByTimeAsync(time);
            return said();
        },
    };
}

test('a refused text has no findings until it is what the hub read again', async () => {
    const { said, type, wait } = dialog([finding]);
    expect(said()).toEqual([80]);
    type(`${free}broken`);
    expect(await wait(600)).toEqual([]);
    expect(type(free)).toEqual([80]);
});

test('a version the hub refuses leaves the findings of the text beside it', async () => {
    const { type, version, wait, marks } = dialog();
    version('1.29 x');
    type(taken);
    expect(await wait(600)).toEqual([80]);
    expect(marks()).toEqual([{ line: 3, severity: 'error' }]);
});

test('a port in the part of another service is said without a line', () => {
    const { said, marks } = dialog([twice]);
    expect(said()).toEqual([80]);
    expect(marks()).toEqual([]);
});

test('a text the hub did not answer about is asked about again', async () => {
    vi.mocked(postJson).mockRejectedValueOnce(new TypeError('Failed to fetch'));
    const { type, wait } = dialog();
    type(taken);
    expect(await wait(600)).toEqual([]);
    expect(await wait(5000)).toEqual([80]);
    await wait(20000);
    expect(postJson).toHaveBeenCalledTimes(2);
});

test('a text typed again while it was being read is asked about again', async () => {
    let answer: () => void = () => {};
    // What comes back first is about another text, so nothing of it may be taken.
    vi.mocked(postJson).mockImplementationOnce(async () => {
        await new Promise<void>((resolve) => (answer = resolve));
        return { compose: 'old', env: '', blocks: [block], warnings: [], ports: [twice], error: null, note: null };
    });
    const { type, wait } = dialog();
    type(taken);
    await wait(600);
    type(`${taken}#`);
    answer();
    expect(await wait(0)).toEqual([]);
    type(taken);
    expect(await wait(600)).toEqual([80]);
    expect(postJson).toHaveBeenCalledTimes(2);
});

test('an emptied version holds back the details, not the text beside them', async () => {
    const { type, version, wait, versionField } = dialog([finding]);
    version('');
    type(`${free}# 1`);
    expect(await wait(600)).toEqual([]);
    expect(vi.mocked(postJson).mock.calls.map(([, sent]) => (sent as { change: string }).change)).toEqual(['block']);
    expect(versionField().value).toBe('');
    type(taken);
    expect(await wait(600)).toEqual([80]);
    await wait(20000);
    expect(postJson).toHaveBeenCalledTimes(2);
});

test('a version longer than a tag may be is said, and never sent or cut', async () => {
    const { type, version, wait, versionField, parts } = dialog();
    const said = () => parts().find(({ props }) => props.role === 'alert')?.props.children;
    version('1'.repeat(128));
    expect(said()).toBeUndefined();
    await wait(600);
    expect(vi.mocked(postJson).mock.lastCall?.[1]).toMatchObject({ change: 'details', version: '1'.repeat(128) });

    const long = '1'.repeat(129);
    version(long);
    expect(said()).toBe('Type a shorter version: a tag has at most 128 characters.');
    expect(versionField().value).toBe(long);
    expect(versionField()['aria-invalid']).toBe(true);
    vi.mocked(postJson).mockClear();
    type(taken);
    expect(await wait(600)).toEqual([80]);
    await wait(20000);
    expect(vi.mocked(postJson).mock.calls.map(([, sent]) => (sent as { change: string }).change)).toEqual(['block']);
});

test('the health check example stays under the text until it is closed', async () => {
    const { type, wait, parts } = dialog([], { ...block, check: 'missing', check_example: '  healthcheck:' });
    const button = () =>
        parts().find(({ type, props }) => type === Button && props['aria-expanded'] !== undefined)?.props;
    const example = () => parts().find(({ type }) => type === CheckExample)?.props;
    expect(button().children).toBe('Health check example');
    expect(example()).toBeUndefined();

    button().onClick();
    expect(example()).toMatchObject({ example: '  healthcheck:', replaces: false });
    const order = parts().map(({ type }) => type);
    expect(order.indexOf(CheckExample)).toBeGreaterThan(order.indexOf(PortFindings));

    // Pasted: the hub reads a check now, so there is no example any more.
    type(`${free}  healthcheck:`);
    await wait(600);
    expect(example()).toBeDefined();
    example().onClose();
    expect(example()).toBeUndefined();
    expect(button()).toBeUndefined();
});
