import { expect, test } from 'vitest';

import { appSignIn } from '@/components/apps/parts';
import type { CatalogApp } from '@/types/apps';

const app = (...states: [string, string?][]) =>
    ({
        installs: states.map(([state, problem]) => ({ sign_in: { state, problem: problem ?? null, through: null } })),
    }) as unknown as CatalogApp;

test('an app shows the sign-in its copies agree on, else the worst that needs somebody', () => {
    expect(appSignIn(app())).toBeNull();
    expect(appSignIn({ installs: [{ sign_in: null }] } as unknown as CatalogApp)).toBeNull();
    expect(appSignIn(app(['wired'], ['wired']))).toEqual({ value: 'wired' });
    expect(appSignIn(app(['wired'], ['not_wired']))).toEqual({ value: 'partial', detail: '1 of 2 connected' });
    expect(appSignIn(app(['wired', 'no group'], ['not_wired']))).toEqual({
        value: 'needs-attention',
        detail: '1 of 2 connected',
    });
    expect(appSignIn(app(['wired', 'no group'], ['failed']))).toEqual({ value: 'failed', detail: '1 of 2 connected' });
});
