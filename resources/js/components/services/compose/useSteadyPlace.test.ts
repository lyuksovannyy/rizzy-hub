import { afterEach, expect, test, vi } from 'vite-plus/test';

import { useSteadyPlace } from '@/components/services/compose/useSteadyPlace';
import { stage } from '@/test/stage';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/test/stage')).hooks,
}));

afterEach(() => vi.unstubAllGlobals());

test('the page scrolls by what grows above the text somebody types in, and only then', () => {
    let grown = () => {};
    let top = 400;
    const editor = {};
    const page = { activeElement: editor as object | null };
    const window = { scrollY: 100, scrollBy: vi.fn(({ top: by }: { top: number }) => (window.scrollY += by)) };
    vi.stubGlobal('window', window);
    vi.stubGlobal('document', page);
    vi.stubGlobal(
        'ResizeObserver',
        class {
            constructor(tell: () => void) {
                grown = tell;
            }
            observe() {}
            disconnect() {}
        },
    );
    const card = {
        parentElement: {},
        contains: (element: object | null) => element === editor,
        getBoundingClientRect: () => ({ top: top - window.scrollY }),
    };
    stage(() => useSteadyPlace({ current: card as unknown as HTMLElement }))();

    top += 142;
    grown();
    expect(window.scrollY).toBe(242);
    // Its own height changes nothing, and neither does somebody's scrolling in between.
    window.scrollY = 300;
    grown();
    expect(window.scrollY).toBe(300);
    top -= 142;
    grown();
    expect(window.scrollY).toBe(158);

    page.activeElement = null;
    top += 142;
    grown();
    page.activeElement = editor;
    grown();
    expect(window.scrollBy).toHaveBeenCalledTimes(2);
});
