import { expect, test } from 'vite-plus/test';

import { moreAbout, updateAction } from '@/lib/imageUpdates';
import type { ImageStanding } from '@/types/maintenance';

const standing: ImageStanding = {
    state: 'available',
    image: 'docker.io/library/nginx:1.27',
    version: null,
    detail: null,
    held_back: false,
    blocked: false,
    checked_at: '2026-12-28T04:05:00Z',
};
const action = (changed: Partial<ImageStanding>) =>
    updateAction({ service: 'uuid', name: 'web', title: 'Web', standing: { ...standing, ...changed } });

test('only something newer can be installed', () => {
    expect(action({})?.reason).toBeNull();
    expect(action({ state: 'current' })).toBeNull();
    expect(action({ state: 'unknown' })).toBeNull();
    expect(updateAction({ service: 'uuid', name: 'web', title: 'Web', standing: undefined })).toBeNull();
});

test('the question says what is known to speak against it', () => {
    expect(action({ version: '1.27.4' })?.confirm).toMatch(/^Update Web\? Version 1\.27\.4 is downloaded/);
    expect(action({ held_back: true })?.confirm).toContain('did not work here before');
    expect(action({ detail: 'web keeps data in an unnamed volume.' })?.confirm).toContain('unnamed volume');
});

test('what only the repository can change is refused with its reason', () => {
    expect(action({ blocked: true, detail: 'Change the version in the repository.' })?.reason).toBe(
        'Change the version in the repository.',
    );
});

test('a state that is old by now does not pass for an answer', () => {
    expect(moreAbout({ ...standing, state: 'unknown', checked_at: null })).toBe('Not checked since its last deploy');
    expect(moreAbout({ ...standing, held_back: true })).toContain('waits for another');
    expect(moreAbout(standing)).toBeNull();
});
