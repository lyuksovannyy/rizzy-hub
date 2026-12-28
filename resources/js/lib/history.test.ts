import { describe, expect, test } from 'vite-plus/test';

import {
    causeAndOutcome,
    dayLabel,
    duration,
    humanSize,
    operationLabel,
    secondsBetween,
    shortCause,
    versionOf,
} from '@/lib/history';

describe('duration', () => {
    test('names the two largest units', () => {
        expect([0, 59, 60, 185, 3600, 4320].map(duration)).toEqual([
            '0 s',
            '59 s',
            '1 min',
            '3 min 5 s',
            '1 h',
            '1 h 12 min',
        ]);
    });

    test('has none until there is an end, and never a negative one', () => {
        expect(secondsBetween('2026-12-24T10:00:00Z', null)).toBeNull();
        expect(secondsBetween('2026-12-24T10:00:00Z', '2026-12-24T10:01:30Z')).toBe(90);
        expect(secondsBetween('2026-12-24T10:00:00Z', '2026-12-24T09:59:59Z')).toBe(0);
    });
});

describe('shortCause', () => {
    test('keeps the start, which says what fell', () => {
        const fell = "web doesn't stay up: it exited with code 2 and was started again 190 times.";
        expect(shortCause(fell)).toBe(fell);
        const long = shortCause(`${fell} ${'Its last words were these. '.repeat(5)}`);
        expect(long).toMatch(/^web doesn't stay up: it exited with code 2 .*[a-z]…$/);
        expect(long.length).toBeLessThanOrEqual(121);
    });

    test('keeps the last cause and drops what the engine puts around it', () => {
        const id = 'f3'.repeat(32);
        const reason = `web could not be started: \`podman\` failed: Error: unable to start container "${id}": rootlessport cannot expose privileged port: listen tcp4 10.99.0.1:8080: bind: cannot assign requested address The version before it runs again.`;
        expect(shortCause(reason)).toBe(
            'web could not be started … listen tcp4 10.99.0.1:8080: bind: cannot assign requested address',
        );
        expect(causeAndOutcome(reason).outcome).toBe('The version before it runs again.');
        expect(causeAndOutcome('no such image')).toEqual({ cause: 'no such image', outcome: null });
    });

    test('leaves a short reason alone and cuts one without words', () => {
        expect(shortCause('`podman` failed: no such image')).toBe('no such image');
        expect(shortCause('x'.repeat(200))).toBe(`${'x'.repeat(120)}…`);
    });
});

describe('versionOf', () => {
    test('names the commit, else the images', () => {
        expect(versionOf({ commit: '0123456789abcdef', images: ['web:1'] })).toBe('0123456789ab');
        expect(versionOf({ commit: null, images: ['web:1', 'postgres:17'] })).toBe('web:1, postgres:17');
        expect(versionOf({ commit: null, images: ['a:1', 'b:1', 'c:1', 'd:1'] })).toBe('a:1, b:1 and 2 more');
        expect(versionOf({ commit: null, images: [] })).toBeNull();
    });
});

describe('labels', () => {
    test('calls a rollback by its name', () => {
        expect(operationLabel({ action: 'deploy', trigger: 'rollback' })).toBe('Rollback');
        expect(operationLabel({ action: 'deploy', trigger: null })).toBe('Deploy');
    });

    test('keeps a day where it is, whatever the time zone', () => {
        expect(dayLabel('2026-12-24')).toContain('24');
        expect(dayLabel('someday')).toBe('someday');
    });

    test('sizes in binary units', () => {
        expect([512, 1536, 5 * 1024 ** 3].map(humanSize)).toEqual(['512 B', '1.5 KiB', '5.0 GiB']);
    });
});
