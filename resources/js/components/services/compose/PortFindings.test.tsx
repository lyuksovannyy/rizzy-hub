import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test, vi } from 'vite-plus/test';

import PortFindings, { marksOf } from '@/components/services/compose/PortFindings';
import { elementsIn } from '@/test/stage';
import type { PortFinding } from '@/types/ports';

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
    const onLine = vi.fn();
    const parts = elementsIn(PortFindings({ findings: [doubt, taken], lineOf, onLine }));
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

    expect(said).toBe(`${taken.message} ${doubt.message}`);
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
    expect(drawn([taken])).not.toContain('Warning: ');
});
