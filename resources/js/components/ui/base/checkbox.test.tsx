import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import { Checkbox } from './checkbox';

test('a checkbox for some of several says so and is drawn as such', () => {
    const some = renderToStaticMarkup(<Checkbox indeterminate aria-label="Images" />);
    expect(some).toContain('aria-checked="mixed"');
    expect(some).toMatch(
        /data-indeterminate=""[^>]*data-slot="checkbox-indicator"|data-slot="checkbox-indicator"[^>]*data-indeterminate=""/,
    );
});
