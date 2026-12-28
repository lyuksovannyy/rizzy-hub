import { beforeEach, expect, test, vi } from 'vite-plus/test';

import { useMiddlewares } from '@/components/network/MiddlewareFields';
import MiddlewareForm from '@/components/network/MiddlewareForm';
import type { MiddlewareChoice } from '@/components/network/middlewares';
import { getJson } from '@/lib/http';
import { elementsIn, stage } from '@/test/stage';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/test/stage')).hooks,
}));
vi.mock('@/lib/http', () => ({ getJson: vi.fn() }));
vi.mock('@/components/network/MiddlewareForm', () => ({ default: () => null }));

const family: MiddlewareChoice = {
    value: 'family',
    name: 'Family',
    kind: 'ip_allow',
    summary: 'Lets in 1 address',
    needs_visitors: true,
};

beforeEach(() => vi.mocked(getJson).mockReset());

/** What is ticked after a middleware was made inside the form of a domain. */
async function madeInside({ proxied }: { proxied: boolean }) {
    vi.mocked(getJson).mockResolvedValueOnce({ installs: [], middlewares: [] });
    const draw = stage(() => useMiddlewares({ protocol: 'http', proxied, onCreating: () => {} }));
    const fields = () => elementsIn(draw().fields({}))[0].props;
    await vi.waitFor(() => expect(fields().choices).not.toBeNull());

    fields().create.props.onClick();
    vi.mocked(getJson).mockResolvedValueOnce({ installs: [], middlewares: [family] });
    elementsIn(draw().creator)
        .find(({ type }) => type === MiddlewareForm)!
        .props.onSaved();
    await vi.waitFor(() => expect(fields().choices.middlewares).toEqual([family]));

    expect(fields().made).toBe('family');
    return fields().picked;
}

test('a middleware made inside the form is ticked only where it can stand', async () => {
    expect(await madeInside({ proxied: false })).toEqual(['family']);
    expect(await madeInside({ proxied: true })).toEqual([]);
});
