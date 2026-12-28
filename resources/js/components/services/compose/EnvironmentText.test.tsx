import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test, vi } from 'vite-plus/test';

import EnvironmentText from '@/components/services/compose/EnvironmentText';
import type { ServiceTexts } from '@/components/services/useServiceTexts';

vi.mock('@/components/ui/CodeEditor', () => ({
    default: ({ defaultValue }: { defaultValue: string }) => <pre>{defaultValue}</pre>,
}));

const environment = (open: boolean, texts: Partial<ServiceTexts> = {}) =>
    renderToStaticMarkup(
        <EnvironmentText
            open={open}
            onOpenChange={() => {}}
            texts={
                {
                    env: 'TZ=UTC\nSECRET_X=hunter2',
                    revisions: { compose: 0, env: 0 },
                    dirty: { compose: false, env: true },
                    errors: {},
                    opening: false,
                    ...texts,
                } as ServiceTexts
            }
        />,
    );

test('a draft or an error does not open the environment, and both are said beside it', () => {
    const closed = environment(false, { errors: { env: 'Line 2 has no name.' } });
    expect(closed).toContain('2 variables, not saved');
    expect(closed.split('</details>')[1]).toContain('Line 2 has no name.');
    expect(closed).not.toContain('<details open');
    expect(closed).not.toContain('hunter2');

    expect(environment(true)).toContain('<details open');
    expect(environment(true)).toContain('hunter2');
});
