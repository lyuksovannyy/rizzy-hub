import { describe, expect, it } from 'vitest';

import type { Host } from '@/components/network/hosts';
import { changesOf, GONE, pickedWith, signInOf, whyNot } from '@/components/network/middlewares';
import type { MiddlewareChoice } from '@/components/network/middlewares';

const host = (of: Partial<Host>) => ({ guard: 'open', authentik: null, middlewares: [], ...of }) as unknown as Host;
const choice = (of: Partial<MiddlewareChoice>): MiddlewareChoice => ({
    value: 'office',
    name: 'Office',
    kind: 'ip_allow',
    summary: 'Lets in 10.0.0.1',
    needs_visitors: true,
    ...of,
});

describe('what a form sends about middlewares and the sign-in', () => {
    const guarded = host({
        guard: 'guarded',
        authentik: 'auth',
        middlewares: [{ value: 'office', name: 'Office', kind: 'ip_allow', readable: true }],
    });

    it('leaves out what was not changed', () => {
        expect(changesOf(guarded, { picked: ['office'], signIn: 'auth' })).toEqual({});
        expect(changesOf(undefined, { picked: [], signIn: '' })).toEqual({});
    });

    it('sends an empty list and an empty sign-in when they were taken off', () => {
        expect(changesOf(guarded, { picked: [], signIn: '' })).toEqual({ middlewares: [], authentik: '' });
        expect(changesOf(undefined, { picked: ['office'], signIn: 'auth' })).toEqual({
            middlewares: ['office'],
            authentik: 'auth',
        });
    });

    it('keeps a host closed whose Authentik is gone until somebody chooses', () => {
        const lost = host({ guard: 'closed' });
        expect(signInOf(lost)).toBe(GONE);
        expect(changesOf(lost, { picked: [], signIn: GONE })).toEqual({});
        expect(changesOf(lost, { picked: [], signIn: '' })).toEqual({ authentik: '' });
    });
});

describe('what goes together', () => {
    const family = choice({ value: 'family', name: 'Family', kind: 'basic_auth', needs_visitors: false });
    const nothing = { picked: [], signIn: '', proxied: false };

    it('is one of a password and the sign-in', () => {
        expect(whyNot(family, nothing)).toBeNull();
        expect(whyNot(family, { ...nothing, signIn: 'auth' })).toMatch('Authentik');
        expect(whyNot({ ...family, value: 'guests' }, { ...nothing, picked: [family] })).toMatch('Family');
        expect(whyNot(family, { ...nothing, picked: [family] })).toBeNull();
    });

    it('is no address rule behind Cloudflare', () => {
        expect(whyNot(choice({}), { ...nothing, proxied: true })).toMatch('Cloudflare');
        expect(whyNot(family, { ...nothing, proxied: true })).toBeNull();
    });

    it('ticks one that was just made only when it can stand beside the rest', () => {
        const office = choice({});
        const guests = { ...family, value: 'guests' };
        const beside = { all: [office, family, guests], picked: ['compress'], signIn: '', proxied: false };

        expect(pickedWith([family], beside)).toEqual(['compress', 'family']);
        expect(pickedWith([family], { ...beside, signIn: 'auth' })).toEqual(['compress']);
        expect(pickedWith([office], { ...beside, proxied: true })).toEqual(['compress']);
        expect(pickedWith([family, guests], beside)).toEqual(['compress', 'family']);
    });

    it('is nothing whose options are lost', () => {
        expect(whyNot(choice({ summary: null }), nothing)).toMatch('can’t be read');
    });
});
