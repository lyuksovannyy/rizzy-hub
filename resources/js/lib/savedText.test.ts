import { expect, test } from 'vite-plus/test';

import { afterSave, changesToSave, isEdited, takeOver, untouched } from './savedText';

const saved = { text: 'A=1', version: 'one' };
const changed = { text: 'A=1\nADMIN_PASSWORD=x', version: 'two' };
const opened = untouched(saved);

test('a text nobody touched follows what the hub changed', () => {
    expect(takeOver(opened, changed)).toEqual(untouched(changed));
    expect(takeOver(opened, saved)).toBe(opened);
});

test('unsaved edits stay, with the state they were made on', () => {
    const edited = { ...opened, text: 'A=2' };

    expect(takeOver(edited, changed)).toBe(edited);
    expect(isEdited(edited, changed)).toBe(true);
});

test('an edit that turns out to be what the hub has is none any more', () => {
    const edited = { ...opened, text: changed.text };

    expect(isEdited(edited, saved)).toBe(true);
    expect(takeOver(edited, changed)).toEqual(untouched(changed));
});

test('a draft from another time is an edit until it equals the text of the hub', () => {
    const draft = { text: 'A=1', opened: { text: null, version: 'old' } };

    expect(isEdited(draft, changed)).toBe(true);
    expect(isEdited(draft, saved)).toBe(false);
});

test('after a save the editor shows what the hub made of it', () => {
    const edited = { ...opened, text: 'A=2' };
    const merged = { text: 'A=2\nADMIN_PASSWORD=x', version: 'three' };

    expect(afterSave(edited, 'A=2', merged, true)).toEqual(untouched(merged));
    // The port 8080 is saved as the 8080:8080 the hub had all along.
    const pair = { text: '- "8080:8080"', version: 'one' };
    expect(afterSave({ text: '- 8080', opened: pair }, '- 8080', pair, false)).toEqual(untouched(pair));
});

test('what was typed while a save ran is an edit of what was saved', () => {
    const typedOn = { ...opened, text: 'A=2 typed on' };
    const asSent = { text: 'A=2', version: 'three' };
    const merged = { text: 'A=2\nADMIN_PASSWORD=x', version: 'three' };

    expect(afterSave(typedOn, 'A=2', asSent, true)).toEqual({ text: 'A=2 typed on', opened: asSent });
    expect(afterSave(typedOn, 'A=2', merged, false)).toEqual({ text: 'A=2 typed on', opened: merged });
    // From `merged` the hub would read ADMIN_PASSWORD as taken out on purpose.
    expect(afterSave(typedOn, 'A=2', merged, true)).toBe(typedOn);
});

test('the hub trimming a text it saved is no change', () => {
    const typed = { ...opened, text: 'A=2\n' };
    const trimmed = afterSave(typed, typed.text, { text: 'A=2', version: 'three' }, true);

    expect(trimmed.text).toBe('A=2\n');
    expect(takeOver(trimmed, changed)).toEqual(untouched(changed));
});

test('line endings alone are no edit, whichever way the file was saved', () => {
    const windows = { text: 'a: 1\r\nb: 2\r\n', version: 'one' };
    const newer = { text: 'a: 1\r\nb: 3\r\n', version: 'two' };

    expect(takeOver({ text: 'a: 1\nb: 2\n', opened: windows }, newer)).toEqual(untouched(newer));
    expect(isEdited({ text: 'a: 1\nb: 5\n', opened: windows }, newer)).toBe(true);
});

test('a save leaves out an environment nobody edited, so the hub keeps every variable', () => {
    const hub = { compose: { text: 'services: {}\r\n', version: 'c1' }, env: saved };
    const texts = { compose: untouched(hub.compose), env: opened };
    expect(changesToSave(texts, hub)).toEqual({ compose: hub.compose.text, compose_opened: 'c1' });

    const old = { text: null, version: 'c0' };
    expect(changesToSave({ compose: { text: 'services:', opened: old }, env: { ...opened, text: '' } }, hub)).toEqual({
        compose: 'services:',
        compose_opened: 'c0',
        env: '',
        env_opened: 'one',
    });
});
