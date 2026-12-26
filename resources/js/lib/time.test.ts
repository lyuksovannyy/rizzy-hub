import { expect, test } from 'vite-plus/test';

import { formatTime, isTimestamp, setHubZone } from '@/lib/time';

test('an exact time is told in the zone of the hub', () => {
    const at = '2026-12-24T23:30:00Z';
    setHubZone('Asia/Tokyo');
    expect(formatTime(at)).toMatch(/25/);
    setHubZone('America/New_York');
    expect(formatTime(at)).toMatch(/24/);
    setHubZone('Nowhere/Land');
    expect(formatTime(at)).toMatch(/2026/);
    setHubZone(null);
});

test('a timestamp is told from other text that holds a date', () => {
    expect(isTimestamp('2026-11-05T14:30:38.439Z')).toBe(true);
    expect(isTimestamp('2026-11-05T14:30:38+01:00')).toBe(true);
    expect(isTimestamp('2026-11-05')).toBe(false);
    expect(isTimestamp('backup-2026-11-05T14:30:38Z.tar')).toBe(false);
    expect(isTimestamp(20261105)).toBe(false);
});
