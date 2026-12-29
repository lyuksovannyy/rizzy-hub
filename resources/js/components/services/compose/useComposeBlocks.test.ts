import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';

import { useComposeBlocks } from '@/components/services/compose/useComposeBlocks';
import type { ServiceTexts } from '@/components/services/useServiceTexts';
import { postJson } from '@/lib/http';
import { stage } from '@/test/stage';
import type { PortFinding } from '@/types/ports';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/test/stage')).hooks,
}));
vi.mock('@/lib/http', () => ({ postJson: vi.fn() }));

const against = (port: string): PortFinding => ({
    severity: 'error',
    service: 'web',
    other: null,
    line: 6,
    block_line: 5,
    port: Number(port),
    message: `Port ${port} on home belongs to the proxy.`,
});
const findingsIn = (compose: string) => [...compose.matchAll(/\b(80|443):/g)].map(([, port]) => against(port));

beforeEach(() => {
    vi.useFakeTimers();
    vi.mocked(postJson)
        .mockReset()
        .mockImplementation(async (_, texts) => {
            const { compose } = texts as { compose: string };
            return { compose, env: '', blocks: [], warnings: [], ports: findingsIn(compose), error: null, note: null };
        });
});
afterEach(() => vi.useRealTimers());

/** The hook over a file whose saved text and draft a test changes. */
function page(savedText: string, draft = savedText) {
    let saved = savedText;
    let compose = draft;
    let revision = 0;
    const draw = stage(() =>
        useComposeBlocks({
            service: 'blog',
            texts: {
                compose,
                env: '',
                revisions: { compose: revision, env: 0 },
                dirty: { compose: compose !== saved, env: false },
            } as ServiceTexts,
            saved: { blocks: [], warnings: [], ports: findingsIn(saved), error: null },
            active: true,
        }),
    );
    const ports = () => draw().ports.map(({ port }) => port);
    ports();
    return {
        ports,
        type: (text: string) => {
            compose = text;
            return ports();
        },
        /** By anything but the editor: a stored draft, or a discarded one. */
        put: (text: string) => {
            compose = text;
            revision++;
            return ports();
        },
        save: () => {
            saved = compose;
            return ports();
        },
        pause: async () => {
            await vi.advanceTimersByTimeAsync(500);
            return ports();
        },
    };
}

test('a discarded draft takes its findings with it', async () => {
    const { type, put, pause } = page('8085:80 ');
    type('80:80 ');
    expect(await pause()).toEqual([80]);

    expect(put('8085:80 ')).toEqual([]);
    expect(type('8085:80 #')).toEqual([]);
    expect(await pause()).toEqual([]);
});

test('a text saved before the hub read it is not judged by the one before', async () => {
    const { type, save, pause } = page('8085:80 ');
    type('80:80 ');
    await pause();
    expect(type('8086:80 ')).toEqual([80]);

    expect(save()).toEqual([]);
    expect(type('8086:80 #')).toEqual([]);
});

test("a stored draft isn't judged by the saved file", async () => {
    const { put, pause } = page('80:80 ');
    expect(put('443:80 ')).toEqual([]);
    expect(await pause()).toEqual([443]);

    expect(page('80:80 ', '8085:80 ').ports()).toEqual([]);
});

test('typing on from the saved file keeps its findings until the hub answers', async () => {
    const { ports, type, pause } = page('80:80 ');
    expect(ports()).toEqual([80]);
    expect(type('80:80 #')).toEqual([80]);
    expect(type('443:80 ')).toEqual([80]);
    expect(await pause()).toEqual([443]);
});
