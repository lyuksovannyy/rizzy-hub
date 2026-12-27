import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import { brands } from '@/components/ui/brands';
import { BrandIcon } from '@/components/ui/Icon';

test('a logo brings nothing that reaches other icons on the page', () => {
    for (const [name, { markup, viewBox }] of Object.entries(brands)) {
        expect(markup, name).not.toMatch(/<style|class=|<title|<script/);
        expect(viewBox.split(' '), name).toHaveLength(4);
        // Every id is one that ui/Icon makes unique per use.
        for (const [, id] of markup.matchAll(/\bid="([^"]*)"/g)) expect(id, name).toMatch(/^ID-/);
        for (const [, id] of markup.matchAll(/url\(#([^)]*)\)/g)) expect(markup, name).toContain(`id="${id}"`);
    }
});

test('a product without a logo gets a plain icon', () => {
    const plain = renderToStaticMarkup(<BrandIcon name="constructor" />);
    expect(plain).toContain('rune-icon');
    expect(renderToStaticMarkup(<BrandIcon name="garage" />)).not.toBe(plain);
});
