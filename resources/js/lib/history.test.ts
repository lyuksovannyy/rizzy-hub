import { describe, expect, test } from 'vite-plus/test';

import { dayLabel, duration, humanSize, operationLabel, secondsBetween, shortCause } from '@/lib/history';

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
    test('keeps the end, which tells failures of one kind apart', () => {
        const pull = 'Error: unable to copy from source docker://docker.io/library/nginx:1.28: reading manifest';
        expect(shortCause(`${pull}: toomanyrequests: You have reached your unauthenticated pull rate limit`)).toBe(
            'toomanyrequests: You have reached your unauthenticated pull rate limit',
        );
        expect(shortCause(`${pull}: manifest unknown`)).toBe('reading manifest: manifest unknown');
    });

    test('leaves a short reason and one without parts alone', () => {
        expect(shortCause('podman failed: no such image')).toBe('podman failed: no such image');
        expect(shortCause('x'.repeat(200))).toBe('x'.repeat(200));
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
