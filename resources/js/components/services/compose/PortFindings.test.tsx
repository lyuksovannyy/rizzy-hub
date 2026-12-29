import { renderToStaticMarkup } from 'react-dom/server';
import { beforeEach, expect, test, vi } from 'vite-plus/test';

import PortFindings, { marksOf } from '@/components/services/compose/PortFindings';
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

const doubt: PortFinding = {
    severity: 'warning',
    service: 'web',
    other: null,
    line: 6,
    block_line: 5,
    port: 500,
    message: 'Port 500 on home may need root: Podman usually opens ports from 1024 up only.',
};
const taken: PortFinding = {
    ...doubt,
    severity: 'error',
    line: 9,
    block_line: 8,
    port: 8080,
    message: 'Port 8080 on home belongs to Blog. Write 8081:80 under ports of web.',
};
const lineOf = ({ line }: PortFinding) => line;
const drawn = (findings: PortFinding[]) =>
    renderToStaticMarkup(<PortFindings findings={findings} lineOf={lineOf} onLine={() => {}} />);

test('errors come first and a line leads into the editor', () => {
    staged.on = true;
    const onLine = vi.fn();
    const parts = elementsIn(stage(() => PortFindings({ findings: [doubt, taken], lineOf, onLine }))());
    const buttons = parts.filter(({ type }) => type === 'button');

    expect(buttons.map(({ props }) => props.children.join(''))).toEqual(['Line 9', 'Line 6']);
    buttons[0].props.onClick();
    expect(onLine).toHaveBeenCalledExactlyOnceWith(9);
    expect(marksOf([doubt, taken], lineOf)).toEqual([
        { line: 6, severity: 'warning' },
        { line: 9, severity: 'error' },
    ]);
});

test('what is read out has no line numbers', () => {
    const [, said] = /<p role="status"[^>]*>([^<]*)<\/p>/.exec(drawn([doubt, taken]))!;

    expect(said).toBe(`${taken.message} Warning: ${doubt.message}`);
});

test('only what is new is read out', () => {
    staged.on = true;
    let findings = [doubt];
    const draw = stage(() => PortFindings({ findings, lineOf, onLine: () => {} }));
    const said = (next: PortFinding[]) => {
        findings = next;
        return elementsIn(draw()).find(({ props }) => props.role === 'status')!.props.children;
    };

    expect(said([doubt])).toBe(`Warning: ${doubt.message}`);
    expect(said([taken, doubt])).toBe(taken.message);
    // Moved by an Enter above them.
    expect(said([taken, { ...doubt, line: 7 }])).toBe(taken.message);
    expect(said([taken])).toBe('');
});

test('two findings on one line are told apart by what each says', () => {
    staged.on = true;
    const findings = [taken, { ...taken, port: 80, message: 'Port 80 on home belongs to the proxy.' }];
    const parts = elementsIn(stage(() => PortFindings({ findings, lineOf, onLine: () => {} }))());
    const about = parts
        .filter(({ type }) => type === 'button')
        .map((button) => parts.find(({ props }) => props.id === button.props['aria-describedby'])!.props.children);

    expect(about).toEqual(findings.map(({ message }) => message));
});

test('a finding without a line has no button', () => {
    const shown = drawn([{ ...taken, line: null }]);

    expect(shown).toContain(`<ul aria-label="Ports"`);
    expect(shown).toContain(taken.message);
    expect(shown).not.toContain('<button');
    expect(marksOf([{ ...taken, line: null }], lineOf)).toEqual([]);
});

test('the place for reading out is there before anything is said', () => {
    expect(drawn([])).toBe('<p role="status" class="sr-only"></p>');
});

test('a warning is told from an error without its colour', () => {
    expect(drawn([doubt])).toContain('<span class="sr-only">Warning: </span>');
    expect(drawn([doubt])).toContain('text-warning-icon');
    expect(drawn([taken])).not.toContain('Warning: ');
});
