import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import ResizeHandle from './ResizeHandle';

test('the handle tells its height and its limits without being seen', () => {
    const html = renderToStaticMarkup(
        <ResizeHandle label="Compose file" lines={18} lineHeight={19} onResize={() => {}} onReset={() => {}} />,
    );

    for (const part of [
        'role="separator"',
        'aria-orientation="horizontal"',
        'aria-label="Height of Compose file"',
        'aria-valuenow="18"',
        'aria-valuemin="4"',
        'aria-valuemax="60"',
        'aria-valuetext="18 lines"',
        'tabindex="0"',
    ]) {
        expect(html).toContain(part);
    }
});
