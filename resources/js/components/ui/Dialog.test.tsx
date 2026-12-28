import { beforeEach, expect, test, vi } from 'vite-plus/test';

import { DialogContent } from '@/components/ui/base/dialog';
import Dialog from '@/components/ui/Dialog';
import { confirm } from '@/lib/confirm';
import { elementsIn, stage } from '@/test/stage';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/test/stage')).hooks,
}));
vi.mock('@/lib/confirm', () => ({ confirm: vi.fn(() => Promise.resolve(false)), isAsking: () => false }));
vi.mock('@/lib/connection', () => ({ useLost: () => null }));

beforeEach(() => vi.mocked(confirm).mockClear());

/** A dialog with one box to tick in it, pressed once with the pointer. */
function pressed({ ticks }: { ticks: boolean }) {
    let isTicked = false;
    const box = { isConnected: true, getAttribute: () => String(isTicked) };
    const onClose = vi.fn();
    const [root] = elementsIn(stage(() => Dialog({ open: true, onClose, title: 'Edit', children: null }))());
    const content = elementsIn(root).find(({ type }) => type === DialogContent)!;
    content.props.ref.current = { querySelectorAll: () => [box] };
    content.props.onPointerDownCapture();
    isTicked = ticks;
    return { onClose, leave: (reason: string) => root.props.onOpenChange(false, { reason }) };
}

test('Escape and a click outside ask before a tick is lost', async () => {
    for (const reason of ['escape-key', 'outside-press']) {
        const { onClose, leave } = pressed({ ticks: true });
        leave(reason);
        await vi.waitFor(() => expect(confirm).toHaveBeenCalledWith('Discard what you typed?', { action: 'Discard' }));
        await Promise.resolve();
        expect(onClose).not.toHaveBeenCalled();
        vi.mocked(confirm).mockClear();
    }

    vi.mocked(confirm).mockResolvedValueOnce(true);
    const { onClose, leave } = pressed({ ticks: true });
    leave('escape-key');
    await vi.waitFor(() => expect(onClose).toHaveBeenCalled());
});

test('nothing is asked where nothing changed, and never by the close button', () => {
    const untouched = pressed({ ticks: false });
    untouched.leave('escape-key');
    expect(untouched.onClose).toHaveBeenCalled();

    const ticked = pressed({ ticks: true });
    ticked.leave('close-press');
    expect(ticked.onClose).toHaveBeenCalled();
    expect(confirm).not.toHaveBeenCalled();
});
