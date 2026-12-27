import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import ColorPicker from '@/components/ui/ColorPicker';
import { isIconName } from '@/components/ui/Icon';
import { leftAddress, nextCell } from '@/components/ui/IconPicker';
import TagField from '@/components/ui/TagField';
import { iconChoices } from '@/lib/iconChoices';

test('every icon on offer exists and has a name of its own', () => {
    expect(Object.keys(iconChoices).filter((name) => !isIconName(name))).toEqual([]);
    const names = Object.values(iconChoices);
    expect(new Set(names).size).toBe(names.length);
});

test('the arrow keys walk a grid and stop at its edges', () => {
    expect(nextCell(0, 'ArrowRight', 10, 4)).toBe(1);
    expect(nextCell(1, 'ArrowDown', 10, 4)).toBe(5);
    expect(nextCell(5, 'ArrowUp', 10, 4)).toBe(1);
    expect(nextCell(7, 'ArrowDown', 10, 4)).toBeNull();
    expect(nextCell(0, 'ArrowLeft', 10, 4)).toBeNull();
    expect(nextCell(3, 'End', 10, 4)).toBe(9);
    expect(nextCell(3, 'a', 10, 4)).toBeNull();
});

test('an address typed without "Use" is taken, refused or left alone', () => {
    const link = 'https://example.com/x.png';
    expect(leftAddress('image', ` ${link} `, '')).toEqual({ icon: link });
    expect(leftAddress('image', link, link)).toBeNull();
    expect(leftAddress('image', ' ', '')).toBeNull();
    expect(leftAddress('image', '', link)).toEqual({ icon: '' });
    expect(leftAddress('image', 'example.com/x.png', '')).toBe('refused');
    expect(leftAddress('image', 'repo:x.png', '')).toBe('refused');
    expect(leftAddress('file', 'repo:x.png', '')).toEqual({ icon: 'repo:x.png' });
    expect(leftAddress('file', 'repo:../x.png', '')).toBe('refused');
});

test('a tag with a space is one chip and is sent whole', () => {
    const html = renderToStaticMarkup(
        <TagField label="Tags" name="tags" value={['home lab', 'infra']} onChange={() => undefined} known={[]} />,
    );
    expect(html).toContain('name="tags" value="home lab,infra"');
    expect(html).toContain('aria-label="Remove home lab"');
    expect(html.match(/aria-label="Remove /g)).toHaveLength(2);
});

test('no colour comes first and is what null picks', () => {
    const html = renderToStaticMarkup(<ColorPicker name="color" value={null} onChange={() => undefined} />);
    expect(html.match(/type="radio"/g)).toHaveLength(8);
    expect(html).toMatch(/^.*?<input[^>]*checked=""[^>]*value=""/);
});
