import { expect, test } from 'vite-plus/test';

import { percent, stretches } from '@/lib/figures';

test('a machine that did not say how full it is has no percentage', () => {
    expect(percent(50, 200)).toBe(25);
    expect(percent(null, 200)).toBeNull();
    expect(percent(0, 0)).toBeNull();
});

test('a line breaks where the server was silent or nobody looked', () => {
    const points = [
        { at: 0, value: 0 },
        { at: 10, value: 100 },
        { at: 20, value: null },
        { at: 30, value: 50 },
        { at: 90, value: 50 },
    ];

    expect(stretches(points, [0, 100], 20)).toEqual([
        'M0.00 100.0L0.00 100.0L10.00 0.0',
        'M30.00 50.0L30.00 50.0',
        'M90.00 50.0L90.00 50.0',
    ]);
});
