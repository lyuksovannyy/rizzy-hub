import { expect, test } from 'vite-plus/test';

import { takeOver } from './savedText';

const opened = { text: 'A=1', version: 'one', revision: 0 };
const changed = { text: 'A=1\nADMIN_PASSWORD=x', version: 'two' };

test('an editor nobody touched starts again with what the hub changed', () => {
    expect(takeOver(opened, 'A=1', opened.text, changed)).toEqual({ ...changed, revision: 1 });
});

test('unsaved edits stay, with the state they were made on', () => {
    expect(takeOver(opened, 'A=2', opened.text, changed)).toBe(opened);
});

test('after a save the editor shows what the hub made of it, without starting again for the same text', () => {
    const merged = { text: 'A=2\nADMIN_PASSWORD=x', version: 'three' };

    expect(takeOver(opened, 'A=2', 'A=2', merged)).toEqual({ ...merged, revision: 1 });
    expect(takeOver(opened, 'A=2', 'A=2', { text: 'A=2', version: 'three' })).toEqual({
        text: 'A=2',
        version: 'three',
        revision: 0,
    });
    expect(takeOver(opened, 'A=2 typed on', 'A=2', merged)).toBe(opened);
});

test('the editor shows the saved text again when the hub makes the one it had of an edit', () => {
    const saved = { text: '- "8080:8080"', version: 'one' };

    expect(takeOver({ ...saved, revision: 0 }, '- 8080', '- 8080', saved)).toEqual({ ...saved, revision: 1 });
});

test('the hub trimming a text it saved is no change', () => {
    const typed = 'A=2\n';
    const trimmed = takeOver(opened, typed, typed, { text: 'A=2', version: 'three' });

    expect(trimmed.revision).toBe(0);
    expect(takeOver(trimmed, typed, trimmed.text, changed)).toEqual({ ...changed, revision: 1 });
});

test('line endings alone are no edit, whichever way the file was saved', () => {
    const windows = { text: 'a: 1\r\nb: 2\r\n', version: 'one', revision: 0 };
    const newer = { text: 'a: 1\r\nb: 3\r\n', version: 'two' };

    expect(takeOver(windows, 'a: 1\nb: 2\n', windows.text, newer)).toEqual({ ...newer, revision: 1 });
    expect(takeOver(windows, 'a: 1\nb: 5\n', windows.text, newer)).toBe(windows);
});
