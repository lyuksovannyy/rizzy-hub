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
    let seenIn: 'tab' | 'question' | null = 'tab';
    /** What the hub has against the saved file, whatever is typed. */
    let against = findingsIn(savedText);
    const draw = stage(() =>
        useComposeBlocks({
            service: 'blog',
            texts: {
                compose,
                env: '',
                revisions: { compose: revision, env: 0 },
                dirty: { compose: compose !== saved, env: false },
            } as ServiceTexts,
            saved: { blocks: [], warnings: [], ports: against, error: null },
            seenIn,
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
            against = findingsIn(saved);
            return ports();
        },
        /** The page's data came anew, with something else against the saved file. */
        reload: (findings: PortFinding[]) => {
            against = findings;
            return ports();
        },
        look: (at: typeof seenIn) => {
            seenIn = at;
            return ports();
        },
        waits: () => draw().waits,
        current: () => draw().current(),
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

test('a text put into the editor over a draft is not judged by that draft', async () => {
    const { type, put, pause } = page('8085:80 ');
    type('80:80 ');
    expect(await pause()).toEqual([80]);
    expect(put('443:80 ')).toEqual([]);
    expect(await pause()).toEqual([443]);
    // From here on it is typed again.
    expect(type('443:80 #')).toEqual([443]);
});

test('an answer that typing has overtaken is not shown', async () => {
    const { type, current, ports } = page('8085:80 ');
    const answer = vi.mocked(postJson).getMockImplementation()!;
    type('80:80 ');
    // Typed on before the hub answers, and what it is asked then stays open.
    vi.mocked(postJson)
        .mockImplementationOnce(async (...sent) => {
            type('8086:80 ');
            return answer(...sent);
        })
        .mockImplementationOnce(() => new Promise(() => {}));
    void current();
    await vi.advanceTimersByTimeAsync(0);

    expect(postJson).toHaveBeenCalledTimes(2);
    expect(ports()).toEqual([]);
});

test('a draft is judged again once something else changed about the saved file', async () => {
    const { type, reload, pause } = page('8085:80 ');
    type('8086:80 ');
    await pause();
    await pause();
    expect(postJson).toHaveBeenCalledOnce();

    vi.mocked(postJson).mockResolvedValueOnce({
        compose: '8086:80 ',
        env: '',
        blocks: [],
        warnings: [],
        ports: [against('8086')],
        error: null,
        note: null,
    });
    expect(reload([against('8085')])).toEqual([]);
    expect(await pause()).toEqual([8086]);
});

test('a draft is judged again each time somebody comes to look, also when nothing is against the saved file', async () => {
    const { type, look, pause } = page('8085:80 ');
    type('80:80 ');
    expect(await pause()).toEqual([80]);

    // The port is freed on another tab.
    vi.mocked(postJson).mockImplementation(async () => ({
        compose: '80:80 ',
        env: '',
        blocks: [],
        warnings: [],
        ports: [],
        error: null,
        note: null,
    }));
    look(null);
    await pause();
    expect(postJson).toHaveBeenCalledOnce();
    look('tab');
    await vi.advanceTimersByTimeAsync(0);
    expect(look('tab')).toEqual([]);
    expect(postJson).toHaveBeenCalledTimes(2);

    look('question');
    await pause();
    await pause();
    expect(postJson).toHaveBeenCalledTimes(3);
});

test('a question about a draft nobody read yet asks at once, and says while the hub has not answered', async () => {
    const { look, ports, waits } = page('8085:80 ', '80:80 ');
    look(null);
    vi.mocked(postJson).mockRejectedValueOnce(new Error());
    look('question');
    expect(waits()).toBe('asked');
    await vi.advanceTimersByTimeAsync(0);
    expect(postJson).toHaveBeenCalledOnce();
    expect(waits()).toBe('unanswered');

    // Who asks anew doesn't wait for the next try.
    look(null);
    look('question');
    expect(waits()).toBe('asked');
    await vi.advanceTimersByTimeAsync(0);
    expect(ports()).toEqual([80]);
    expect(waits()).toBeNull();

    // What it said last stands until it says otherwise.
    look(null);
    expect(look('question')).toEqual([80]);
    expect(waits()).toBeNull();
});
