import { expect, test, vi } from 'vite-plus/test';

import { formatTime, isTimestamp, listen, opposite, setHubZone, timeAgo, timeIn } from '@/lib/time';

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

test('a time is told in English in every form', () => {
    vi.useFakeTimers({ now: Date.parse('2026-12-27T18:30:00Z') });
    setHubZone('Europe/Berlin');
    const at = '2026-12-27T14:30:00.123456789Z';
    expect(timeIn(at, 'relative')).toBe('4 hours ago');
    expect(timeIn(at, 'full')).toBe('27 Dec 2026, 15:30');
    expect(timeIn(at, 'date')).toBe('27 Dec 2026');
    expect(timeIn(at, 'time')).toBe('15:30');
    expect(timeIn('2026-12-27T23:05:00Z', 'full')).toBe('28 Dec 2026, 00:05');
    expect(timeAgo('2026-12-27T18:29:45Z')).toBe('now');
    expect(timeAgo('2026-12-26T18:00:00Z')).toBe('yesterday');
    expect(timeAgo('2026-12-27T21:30:00Z')).toBe('in 3 hours');
    expect(timeIn('soon', 'relative')).toBe('soon');
    expect(timeIn('soon', 'full')).toBe('soon');
    setHubZone(null);
    vi.useRealTimers();
});

test('hovering tells the other form', () => {
    expect(opposite('relative')).toBe('full');
    expect((['full', 'date', 'day', 'time'] as const).map(opposite)).toEqual(Array(4).fill('relative'));
});

test("a day is counted from the hub's today, whatever the hour", () => {
    vi.useFakeTimers({ now: Date.parse('2026-12-27T23:30:00Z') });
    setHubZone('Europe/Berlin');
    expect(timeIn('2026-12-28', 'day')).toBe('Mon, 28 Dec 2026');
    expect(timeIn('2026-12-28', 'relative')).toBe('today');
    expect(timeIn('2026-12-27', 'relative')).toBe('yesterday');
    expect(timeIn('2026-12-24', 'relative')).toBe('4 days ago');
    setHubZone('America/New_York');
    expect(timeIn('2026-12-28', 'day')).toBe('Mon, 28 Dec 2026');
    expect(timeIn('2026-12-28', 'relative')).toBe('tomorrow');
    setHubZone(null);
    vi.useRealTimers();
});

test('times are told again every minute while somebody looks', () => {
    vi.useFakeTimers({ now: Date.now() });
    const page = Object.assign(new EventTarget(), { hidden: false });
    vi.stubGlobal('document', page);
    const show = (hidden: boolean) => {
        page.hidden = hidden;
        page.dispatchEvent(new Event('visibilitychange'));
    };
    const [first, second] = [vi.fn(), vi.fn()];

    const leave = [listen(first), listen(second)];
    expect(vi.getTimerCount()).toBe(1);
    vi.advanceTimersByTime(120_000);
    expect(first).toHaveBeenCalledTimes(2);
    expect(second).toHaveBeenCalledTimes(2);

    show(true);
    vi.advanceTimersByTime(3_600_000);
    expect(first).toHaveBeenCalledTimes(2);
    // Right at once, not a minute after somebody looks again.
    show(false);
    expect(first).toHaveBeenCalledTimes(3);
    vi.advanceTimersByTime(60_000);
    expect(first).toHaveBeenCalledTimes(4);

    leave.forEach((stop) => stop());
    expect(vi.getTimerCount()).toBe(0);
    show(false);
    expect(vi.getTimerCount()).toBe(0);
    vi.unstubAllGlobals();
    vi.useRealTimers();
});
