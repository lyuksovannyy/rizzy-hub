import { expect, test } from 'vite-plus/test';

import { setHubZone } from '@/lib/time';

import { appendLines, searchLines, showLine, takeEvents } from './logs';

test('events are taken whole, whatever the network cuts them into', () => {
    const [none, rest] = takeEvents('event: lines\ndata: ["a","b');
    expect(none).toEqual([]);
    const [events, left] = takeEvents(`${rest}"]\n\n:\n\nevent: closed\ndata: "ended"\n\nevent: update\ndata: </stre`);
    expect(events).toEqual([
        { name: 'lines', data: ['a', 'b'] },
        { name: 'closed', data: 'ended' },
    ]);
    expect(takeEvents(`${left}am>\n\n`)).toEqual([[], '']);
});

test('the oldest lines go first', () => {
    expect(appendLines(['1', '2'], ['3', '4'], 3)).toEqual([['2', '3', '4'], 1]);
    expect(appendLines(['1'], ['2'], 3)).toEqual([['1', '2'], 0]);
});

test('a line is shown without colour codes, with or without its time', () => {
    const line = `2026-12-24T22:08:35.123456789+01:00 ${String.fromCharCode(27)}[32mINFO${String.fromCharCode(27)}[0m ready`;
    expect(showLine(line, false)).toBe('INFO ready');
    // In the hub's zone, like every other time.
    setHubZone('Asia/Tokyo');
    expect(showLine(line, true)).toBe('2026-12-25 06:08:35  INFO ready');
    setHubZone(null);
    expect(showLine('ssh: connect timed out', true)).toBe('ssh: connect timed out');
});

test('a search keeps the lines with every word', () => {
    expect(searchLines(['GET /a 200', 'GET /b 500', 'POST /b 200'], 'get 500')).toEqual(['GET /b 500']);
    expect(searchLines(['a'], ' ')).toEqual(['a']);
});
