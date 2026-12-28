import { expect, test, vi } from 'vite-plus/test';

import TagField from '@/components/ui/TagField';
import { elementsIn, stage } from '@/test/stage';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/test/stage')).hooks,
}));

test('tags pasted after a typed word stand beside it, and one pasted alone is left to the browser', () => {
    let value: string[] = [];
    const draw = stage(() =>
        TagField({ label: 'Tags', name: 'tags', value, onChange: (tags) => (value = tags), known: [] }),
    );
    const box = () => elementsIn(draw()).find(({ props }) => props.onPaste)!.props;
    const paste = (text: string) => {
        const event = {
            clipboardData: { getData: () => text },
            currentTarget: { selectionStart: box().value.length, selectionEnd: box().value.length },
            preventDefault: vi.fn(),
        };
        box().onPaste(event);
        return event.preventDefault;
    };

    box().onChange({ target: { value: 'home' } });
    expect(box().value).toBe('home');
    expect(paste('lab')).not.toHaveBeenCalled();
    expect(paste('media, backup')).toHaveBeenCalled();
    expect(value).toEqual(['home', 'media', 'backup']);
    expect(box().value).toBe('');
});
