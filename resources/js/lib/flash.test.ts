import { expect, test } from 'vite-plus/test';

import { nextFlash } from './flash';

const failed = { error: 'Push failed: connection refused' };

test('a message outlives the empty flash of a poll and of a query change', () => {
    const shown = nextFlash(null, failed, '/services/a?tab=git');
    const polled = nextFlash(shown, {}, '/services/a?tab=git');
    expect(nextFlash(polled, {}, '/services/a?tab=git&d.page=2').message?.error).toBe(failed.error);
});

test('a new message replaces it, another page drops it', () => {
    const shown = nextFlash(null, failed, '/services/a');
    expect(nextFlash(shown, { toast: 'Deploying' }, '/services/a').message).toEqual({
        toast: 'Deploying',
        error: null,
    });
    expect(nextFlash(shown, {}, '/services').message).toBeNull();
    expect(nextFlash(shown, { toast: 'Removed' }, '/services').message?.toast).toBe('Removed');
});

test('a closed message stays closed, and the same words said again are shown again', () => {
    const closed = { ...nextFlash(null, failed, '/services/a'), message: null };
    expect(nextFlash(closed, failed, '/services/a').message).toBeNull();
    expect(nextFlash(closed, { ...failed }, '/services/a').message?.error).toBe(failed.error);
});
