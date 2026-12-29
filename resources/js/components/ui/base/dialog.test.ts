import { afterEach, expect, test, vi } from 'vite-plus/test';

import { holdTop } from '@/components/ui/base/dialog';

afterEach(() => vi.unstubAllGlobals());

test('a dialog grows downwards, goes up only at the end of the window, and is centred again in another one', () => {
    let changed = () => {};
    let type = () => {};
    vi.stubGlobal(
        'ResizeObserver',
        class {
            constructor(tell: () => void) {
                changed = tell;
            }
            observe() {}
            disconnect() {}
        },
    );
    const popup = {
        offsetHeight: 400,
        style: { marginBlock: '' },
        addEventListener: (_: string, heard: () => void) => (type = heard),
        /** As the browser lays it out in a viewport with a padding of 16. */
        get offsetTop() {
            const margin = parseFloat(this.style.marginBlock);
            return Number.isNaN(margin) ? (viewport.clientHeight - this.offsetHeight) / 2 : 16 + margin;
        },
    };
    const viewport = { clientHeight: 900, querySelector: () => popup };
    holdTop(viewport as unknown as HTMLElement);
    const topAt = (height: number) => {
        popup.offsetHeight = height;
        changed();
        return popup.offsetTop;
    };

    // What it shows is still coming.
    expect(topAt(200)).toBe(350);
    expect(topAt(400)).toBe(250);
    type();
    expect(topAt(440)).toBe(250);
    expect(topAt(380)).toBe(250);
    expect(topAt(800)).toBe(84);
    expect(topAt(1200)).toBe(16);
    viewport.clientHeight = 700;
    expect(topAt(400)).toBe(150);
});
