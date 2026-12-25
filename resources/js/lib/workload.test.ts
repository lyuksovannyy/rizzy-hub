import { expect, test } from 'vite-plus/test';

import { isOff } from '@/lib/workload';

test('a failed deploy does not mean that nothing runs', () => {
    expect(['new', 'stopped'].every(isOff)).toBe(true);
    expect(['failed', 'down', 'partial', 'running'].some(isOff)).toBe(false);
});
