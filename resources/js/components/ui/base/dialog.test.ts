import { afterEach, expect, test, vi } from 'vite-plus/test';

import { holdTop } from '@/components/ui/base/dialog';

afterEach(() => vi.unstubAllGlobals());

// The code editor sends no `input`, and a press can make a dialog grow too.
test.each(['input', 'keydown', 'pointerdown', 'click'])('a dialog grows downwards after %s', (act) => {
    let changed = () => {};
    const listeners = new Map<string, () => void>();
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
        contains: () => true,
        addEventListener: (act: string, heard: () => void) => listeners.set(act, heard),
        /** As the browser lays it out in a viewport with a padding of 16. */
        get offsetTop() {
            const margin = parseFloat(this.style.marginBlock);
            return Number.isNaN(margin) ? (viewport.clientHeight - this.offsetHeight) / 2 : 16 + margin;
        },
    };
    const viewport = { clientHeight: 900, querySelector: () => popup };
    let isField = true;
    vi.stubGlobal('document', { activeElement: { matches: () => isField } });
    holdTop(viewport as unknown as HTMLElement);
    const topAt = (height: number) => {
        popup.offsetHeight = height;
        changed();
        return popup.offsetTop;
    };

    // What it shows is still coming.
    expect(topAt(200)).toBe(350);
    expect(topAt(400)).toBe(250);
    listeners.get(act)!();
    expect(topAt(440)).toBe(250);
    expect(topAt(380)).toBe(250);
    // Past the end of the window too, while a field has the focus.
    expect(topAt(800)).toBe(250);
    expect(topAt(700)).toBe(250);
    isField = false;
    expect(topAt(800)).toBe(84);
    // Too high for the window wherever it stands.
    expect(topAt(1200)).toBe(84);
    expect(topAt(860)).toBe(24);
    viewport.clientHeight = 700;
    expect(topAt(400)).toBe(150);
});
