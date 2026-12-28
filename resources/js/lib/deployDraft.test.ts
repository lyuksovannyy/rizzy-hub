import { expect, test, vi } from 'vite-plus/test';

import { onConfirmRequest } from './confirm';
import { confirmDraft, saveThenDeploy } from './deployDraft';
import { envKey } from './textDraft';

test('a list asks before it deploys a service that has a draft here', async () => {
    const stored = [envKey(1, 'shop')];
    vi.stubGlobal('window', { localStorage: { length: 1, key: (i: number) => stored[i] } });
    const asked = vi.fn();
    onConfirmRequest(({ message, resolve }) => {
        asked(message);
        resolve(false);
    });

    expect(await confirmDraft(1, 'shop')).toBe(false);
    expect(asked).toHaveBeenCalledExactlyOnceWith('This service has a draft in this browser. Deploy the saved file?');
    expect(await confirmDraft(1, 'wiki')).toBe(true);
    expect(await confirmDraft(2, 'shop')).toBe(true);
    expect(asked).toHaveBeenCalledTimes(1);

    onConfirmRequest(null);
    vi.unstubAllGlobals();
});

test('a refused save deploys nothing', async () => {
    const [deploy, refused] = [vi.fn(), vi.fn()];
    await saveThenDeploy(async () => false, deploy, refused);
    expect(deploy).not.toHaveBeenCalled();
    expect(refused).toHaveBeenCalledOnce();

    await saveThenDeploy(async () => true, deploy, refused);
    expect(deploy).toHaveBeenCalledOnce();
    expect(refused).toHaveBeenCalledOnce();
});
