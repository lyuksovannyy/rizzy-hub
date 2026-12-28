import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import WaitButton from './WaitButton';

const render = (seconds: number, disabled?: boolean) =>
    renderToStaticMarkup(
        <WaitButton seconds={seconds} resetKey="" describedBy="differences" disabled={disabled} onClick={() => {}}>
            Restore anyway
        </WaitButton>,
    );
const button = (...args: Parameters<typeof render>) => render(...args).match(/<button [^>]*>/)![0];
const said = (...args: Parameters<typeof render>) => /role="status"[^>]*>([^<]*)</.exec(render(...args))![1];

test('it is shut during the wait, and after it for as long as its caller says', () => {
    expect(button(8)).toContain('disabled=""');
    expect(button(0)).not.toContain('disabled=""');
    expect(button(0, true)).toContain('disabled=""');
});

test('it names what it does and what it warns of', () => {
    expect(button(8)).toContain('aria-describedby="differences"');
    expect(said(8)).toBe('Restore anyway can be pressed in 8 seconds.');
    expect(said(0)).toBe('Restore anyway can be pressed now.');
    // Busy with it, there is nothing to press.
    expect(said(0, true)).toBe('');
});
