import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test, vi } from 'vite-plus/test';

import { addedNote } from '@/components/services/compose/AddDatabase';
import { countVariables, withVariables } from '@/components/services/compose/EnvironmentText';
import { aboutBlocks, BlockCard, isMixed } from '@/components/services/compose/ServiceBlocks';
import { isRetyped, portsAfter, runSteps, stepsOf } from '@/components/services/compose/blockSteps';
import type { Step } from '@/components/services/compose/blockSteps';
import { unsetIn } from '@/components/services/compose/ComposeText';
import {
    changedDetails,
    CheckExample,
    isAnotherMajor,
    isVersionMissing,
    logoOf,
    stillTyped,
} from '@/components/services/compose/ServiceBlockDialog';
import { readAfter, readCurrent } from '@/components/services/compose/useComposeBlocks';
import { blockLineOf, portsOf } from '@/components/services/compose/PortFindings';
import type { ComposeAnswer, ComposeBlock } from '@/types/compose';
import type { PortFinding } from '@/types/ports';

const block: ComposeBlock = {
    service: 'web',
    image: 'nginx:1.27',
    version: '1.27',
    built: false,
    display: { name: 'Front page', icon: null },
    icon: null,
    engine: null,
    update: 'off',
    ports: [],
    volumes: [],
    check: 'in_file',
    check_example: null,
    text: 'web:\n  image: nginx:1.27\n',
    version_reason: null,
    update_reason: null,
    reason: null,
};
const answer: ComposeAnswer = { compose: 'x', env: '', blocks: [], warnings: [], ports: [], error: null, note: null };

test('a file that is broken while it is typed keeps the services it had', () => {
    const before = { blocks: [block], warnings: [], ports: [], error: null };

    expect(readAfter(before, { ...answer, error: 'line 3' })).toMatchObject({ blocks: [block], stale: true });
    // Readable, but not deployable: its services are known.
    const db = { ...block, service: 'db' };
    expect(readAfter(before, { ...answer, blocks: [db], error: 'no image' })).toMatchObject({
        blocks: [db],
        stale: false,
    });
    expect(readAfter(before, { ...answer, compose: ' \n' })).toMatchObject({ blocks: [], stale: false });
});

const taken: PortFinding = {
    severity: 'error',
    service: 'web',
    other: null,
    line: 5,
    block_line: 4,
    port: 80,
    message: 'Port 80 on home belongs to the proxy.',
};

test("a file that can't be read has no findings", () => {
    const before = { blocks: [block], warnings: [], ports: [taken], error: null };

    expect(readAfter(before, { ...answer, blocks: [block], ports: [taken] }).ports).toEqual([taken]);
    expect(readAfter(before, { ...answer, ports: [taken], error: 'line 3' })).toMatchObject({
        blocks: [block],
        ports: [],
        stale: true,
    });
});

test('a port two services publish is said in both', () => {
    const twice = { ...taken, service: 'api', other: 'web' };

    expect(portsOf('web', [taken, twice])).toEqual([taken, twice]);
    expect(portsOf('api', [taken, twice])).toEqual([twice]);
    expect(portsOf('db', [taken, twice])).toEqual([]);
    // On the line of the one that publishes it, which the other's part doesn't have.
    expect(blockLineOf('api', twice)).toBe(4);
    expect(blockLineOf('web', twice)).toBeNull();
});

test('only a refused text silences its ports, not a refused detail beside it', () => {
    const took = { ...answer, ports: [taken] };
    const refused = (step: Step) => ({ step, reason: 'No.' });

    expect(portsAfter({ answer: took, refused: null })).toEqual([taken]);
    expect(portsAfter({ answer: took, refused: refused({ change: 'details', service: 'web' }) })).toEqual([taken]);
    expect(portsAfter({ answer: took, refused: refused({ change: 'block', service: 'web', block: '' }) })).toEqual([]);
    // Nothing was typed into the text, so what was said of it stands.
    expect(portsAfter({ answer: null, refused: refused({ change: 'details', service: 'web' }) })).toBeNull();
});

test('only details that were changed are sent, and an emptied one is sent empty', () => {
    expect(changedDetails({ display_name: 'Front page ', version: '1.27', update: 'off' }, block)).toEqual({});
    expect(changedDetails({ display_name: '', version: '1.28' }, block)).toEqual({ display_name: '', version: '1.28' });
});

test('a service without an icon of its own shows its logo as the default', () => {
    const forgejo = { ...block, display: { name: null, icon: 'brand:forgejo' } };
    expect(logoOf(forgejo)).toBe('brand:forgejo');
    expect(logoOf({ ...forgejo, icon: 'star', display: { name: null, icon: 'star' } })).toBe('containers');
    expect(logoOf({ ...forgejo, icon: 'star', display: { name: null, icon: 'star', logo: 'brand:forgejo' } })).toBe(
        'brand:forgejo',
    );
    expect(logoOf(block)).toBe('containers');
});

test('a detail the hub took follows the text from then on', () => {
    const typed = { version: '1.28', display_name: 'Front ' };
    const read = { ...block, version: '1.28', display: { name: 'Front', icon: null } };
    expect(stillTyped(typed, typed, typed, read, false)).toEqual({ display_name: 'Front ' });
    // Typed on while the hub answered.
    expect(stillTyped({ version: '1.29' }, typed, typed, read, false)).toEqual({ version: '1.29' });
    // The text beside it was edited, so it wins over what is in no request.
    expect(stillTyped({ display_name: 'Front ' }, { display_name: 'Front ' }, {}, read, true)).toEqual({});
});

test('variables nothing sets are named together, once each, and added as empty lines', () => {
    const unset = (name: string) => `${name} is not set; using an empty string`;
    expect(unsetIn([unset('A'), '`web`: the label is ignored', unset('B_1'), unset('A')])).toEqual({
        unset: ['A', 'B_1'],
        others: ['`web`: the label is ignored'],
    });
    expect(withVariables('', ['A'])).toBe('A=\n');
    expect(withVariables('TZ=UTC', ['A', 'B'])).toBe('TZ=UTC\nA=\nB=\n');
});

test('another first number is another major version', () => {
    expect(isAnotherMajor('17.2', '18.1')).toBe(true);
    expect(isAnotherMajor('17.2', '17.4')).toBe(false);
    expect(isAnotherMajor('17-alpine', 'latest')).toBe(false);
    expect(isAnotherMajor(null, '18')).toBe(false);
});

test('variables are counted as the hub reads them', () => {
    expect(countVariables('')).toBe(0);
    expect(countVariables('# A=1\nTZ=UTC\r\n\nB = 2\nTZ=Europe/Berlin\nnothing\n')).toBe(2);
});

test('adding a database says what came and that nothing is stored', () => {
    const added = { ...answer, blocks: [block, { ...block, service: 'db' }] };

    expect(addedNote('PostgreSQL', [block], added, 'web')).toBe(
        'Added PostgreSQL as db. web gets its address in a variable. Its password is in the environment. Nothing is stored until you save.',
    );
});

test('a service is opened from the text as it is now, not from an answer typing has overtaken', async () => {
    const read = (text: string) => ({ blocks: [{ ...block, text }], warnings: [], ports: [], error: null });
    let compose = 'old';
    const ask = vi.fn(async ({ compose: asked }: { compose: string }) => {
        if (asked === 'typed') compose = 'typed on';
        return read(asked);
    });
    const known = ({ compose }: { compose: string }) => (compose === 'old' ? read('old') : null);
    const current = () => readCurrent(() => ({ compose, env: '' }), known, ask);

    expect((await current()).blocks[0].text).toBe('old');
    expect(ask).not.toHaveBeenCalled();
    compose = 'typed';
    expect(await current()).toMatchObject({ compose: 'typed on', blocks: [{ text: 'typed on' }] });
    ask.mockRejectedValueOnce(new TypeError('Failed to fetch'));
    await expect(current()).rejects.toThrow();
});

test('a name typed in the dialog sends no text, and a typed text goes first', () => {
    const name = { change: 'details', service: 'web', display_name: 'Shop' } as const;

    expect(stepsOf('web', 'web:\r\n  image: x\r\n', 'web:\n  image: x\n', [name])).toEqual([name]);
    expect(stepsOf('web', 'web:\n  image: y\n', 'web:\n  image: x\n', [name])).toEqual([
        { change: 'block', service: 'web', block: 'web:\n  image: y\n' },
        name,
    ]);
    expect(isRetyped('a', 'a')).toBe(false);
});

test('each step works on what the last one made, and a refused one stops the rest', async () => {
    const detach = { change: 'detach_volume', service: 'web', target: '/a' } as const;
    const ask = vi.fn(async (compose: string) =>
        compose === 'xyy' ? { ...answer, error: 'No.' } : { ...answer, compose: `${compose}y`, note: 'Stays.' },
    );
    const done = vi.fn();

    const result = await runSteps(ask, 'x', null, [detach, detach, detach, detach], done);
    expect(ask.mock.calls.map(([compose]) => compose)).toEqual(['x', 'xy', 'xyy']);
    expect(result).toMatchObject({ answer: { compose: 'xyy', note: 'Stays. Stays.' }, refused: { reason: 'No.' } });
    expect(done).toHaveBeenCalledTimes(2);
});

test('an emptied version is refused, and one nobody touched is not', () => {
    expect(isVersionMissing(changedDetails({ version: ' ' }, block))).toBe(true);
    expect(isVersionMissing(changedDetails({ version: '' }, { ...block, version: null }))).toBe(false);
    expect(isVersionMissing(changedDetails({ display_name: '' }, block))).toBe(false);
});

test('a file with several applications and databases is grouped by kind, a small one is not', () => {
    const db = { ...block, engine: 'postgres' };

    expect(isMixed([block, block, db, db])).toBe(true);
    expect(isMixed([block, db])).toBe(false);
    expect(isMixed([block, block, block, block])).toBe(false);
});

test('a card says that a health check is missing, and what that means stands once over the cards', () => {
    const said = (check: ComposeBlock['check']) => {
        const card = createElement(BlockCard, { block: { ...block, check }, actions: null });
        return /No health check[^<]*|Health check[^<]*|Its healthcheck[^<]*/.exec(renderToStaticMarkup(card))?.[0];
    };

    expect(said('in_file')).toBeUndefined();
    expect(said('not_needed')).toBeUndefined();
    expect(said('missing')).toBe('No health check in the file');
    expect(said('no_test')).toBe('Its healthcheck names no test, so the hub ignores it');
    expect(said('off')).toBe('Health check switched off');

    const meaning = 'a deploy can only tell that a service starts';
    expect(aboutBlocks([block])).not.toContain(meaning);
    expect(aboutBlocks([block, { ...block, check: 'missing' }, { ...block, check: 'off' }])).toContain(meaning);
});

test('an example of a health check keeps its indent and asks to take the old one out first', () => {
    const example = '  healthcheck:\n    interval: 10s';
    const shown = (replaces: boolean) =>
        renderToStaticMarkup(createElement(CheckExample, { example, replaces, onClose: () => {} }));

    expect(shown(false)).toContain(example);
    expect(shown(false)).toContain('paste it at the end of the text above.</p>');
    expect(shown(true)).toContain('the text above. Remove the healthcheck that is there first.</p>');
});
