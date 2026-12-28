import { expect, test } from 'vite-plus/test';

import { heldBy } from '@/lib/touched';

const control = (props: object, attributes: Record<string, string> = {}) =>
    ({ getAttribute: (name: string) => attributes[name] ?? null, ...props }) as unknown as Element;

test('a tick, a choice and a mark count as changed, and as unchanged once they are back', () => {
    const box = (checked: string) => control({}, { role: 'checkbox', 'aria-checked': checked });
    expect(heldBy(box('false'))).not.toBe(heldBy(box('true')));
    expect(heldBy(box('false'))).toBe(heldBy(box('false')));

    const radio = (checked: boolean) => control({ type: 'radio', value: 'daily', checked });
    expect(heldBy(radio(false))).not.toBe(heldBy(radio(true)));

    const mark = (pressed: string) => control({ type: 'button', value: '' }, { 'aria-pressed': pressed });
    expect(heldBy(mark('false'))).not.toBe(heldBy(mark('true')));
});

test('a field counts by its text', () => {
    expect(heldBy(control({ type: 'text', value: 'nas.lan' }))).toBe('nas.lan');
});
