import { afterEach, expect, test, vi } from 'vite-plus/test';

import { BookmarksWidget } from '@/components/home/widgets';
import { elementsIn, stage } from '@/test/stage';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/test/stage')).hooks,
}));

afterEach(() => vi.unstubAllGlobals());

test('editing bookmarks says what a press does, and Escape ends it', () => {
    let press: ((event: object) => void) | null = null;
    vi.stubGlobal('window', {
        addEventListener: (_: string, heard: (event: object) => void) => (press = heard),
        removeEventListener: () => (press = null),
    });
    const bookmark = { uuid: 'b1', title: 'Mail', url: 'https://mail.lan', icon: null, category: 'Work' };
    const draw = stage(() =>
        BookmarksWidget({
            bookmarks: [bookmark] as never,
            source: 'all' as never,
            minimal: true,
            separators: false,
            editable: true,
        }),
    );
    const parts = () => elementsIn(draw());
    const hint = () => parts().find(({ props }) => props.role === 'status')!.props.children;
    const pencil = () => parts().find(({ props }) => props.label === 'Edit bookmarks')!.props;
    const focus = vi.fn();
    pencil().ref.current = { focus };
    const escape = (isInLayer = false) => press?.({ key: 'Escape', target: { closest: () => isInLayer } });

    expect(hint()).toBeFalsy();
    pencil().onClick();
    expect(hint()).toBe('Press a bookmark or a group to change it.');

    // A menu that is open closes first.
    const edited = parts().find(({ props }) => props.onEdit)!.props;
    edited.onEdit({});
    draw();
    expect(press).toBeNull();
    parts()
        .find(({ props }) => props.entries)!
        .props.onClose();
    draw();
    escape(true);
    expect(pencil().pressed).toBe(true);

    escape();
    expect(pencil().pressed).toBe(false);
    expect(hint()).toBeFalsy();
    expect(focus).toHaveBeenCalledOnce();
});
