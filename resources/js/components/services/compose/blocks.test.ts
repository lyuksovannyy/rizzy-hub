import { expect, test } from 'vite-plus/test';

import { addedNote } from '@/components/services/compose/AddDatabase';
import { countVariables } from '@/components/services/compose/EnvironmentText';
import { changedDetails, isAnotherMajor } from '@/components/services/compose/ServiceBlockDialog';
import { readAfter } from '@/components/services/compose/useComposeBlocks';
import type { ComposeAnswer, ComposeBlock } from '@/types/compose';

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
    text: 'web:\n  image: nginx:1.27\n',
    version_reason: null,
    update_reason: null,
    reason: null,
};
const answer: ComposeAnswer = { compose: 'x', env: '', blocks: [], warnings: [], error: null, note: null };

test('a file that is broken while it is typed keeps the services it had', () => {
    const before = { blocks: [block], warnings: [], error: null };

    expect(readAfter(before, { ...answer, error: 'line 3' })).toMatchObject({ blocks: [block], stale: true });
    // Readable, but not deployable: its services are known.
    const db = { ...block, service: 'db' };
    expect(readAfter(before, { ...answer, blocks: [db], error: 'no image' })).toMatchObject({
        blocks: [db],
        stale: false,
    });
    expect(readAfter(before, { ...answer, compose: ' \n' })).toMatchObject({ blocks: [], stale: false });
});

test('only details that were changed are sent, and an emptied one is sent empty', () => {
    expect(changedDetails({ display_name: 'Front page ', version: '1.27', update: 'off' }, block)).toEqual({});
    expect(changedDetails({ display_name: '', version: '1.28' }, block)).toEqual({ display_name: '', version: '1.28' });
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
