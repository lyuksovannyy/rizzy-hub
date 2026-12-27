import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import WaitButton from './WaitButton';

const button = (seconds: number, disabled?: boolean) =>
    renderToStaticMarkup(
        <WaitButton seconds={seconds} resetKey="" disabled={disabled} onClick={() => {}}>
            Restore anyway
        </WaitButton>,
    ).match(/<button [^>]*>/)![0];

test('it is shut during the wait, and after it for as long as its caller says', () => {
    expect(button(8)).toContain('disabled=""');
    expect(button(0)).not.toContain('disabled=""');
    expect(button(0, true)).toContain('disabled=""');
});
