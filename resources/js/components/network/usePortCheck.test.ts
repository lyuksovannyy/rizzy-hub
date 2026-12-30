import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';

import type { HostnameOptions } from '@/components/network/hostnames';
import type { Host, Protocol } from '@/components/network/hosts';
import { useOutsidePortCheck, usePortCheck } from '@/components/network/usePortCheck';
import { getJson } from '@/lib/http';
import { stage } from '@/test/stage';
import type { PortCheck, PortFinding } from '@/types/ports';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/test/stage')).hooks,
}));
vi.mock('@/lib/http', () => ({ getJson: vi.fn() }));

const service = { uuid: 'blog', name: 'Blog', internal_host: null };
const options: HostnameOptions = {
    domains: [{ name: 'linky.you', cloudflare: true, active: true, remembered: false }],
    unread: [],
    claims: [],
    local_dns: true,
    serving: null,
    ports: ['3000:80'],
    lacks_record: false,
};
const against = (port: number): PortFinding => ({
    severity: 'error',
    service: null,
    other: null,
    line: null,
    block_line: null,
    port,
    message: `Port ${port} on home belongs to Notes.`,
});

beforeEach(() => {
    vi.useFakeTimers();
    vi.mocked(getJson)
        .mockReset()
        .mockResolvedValue({ finding: against(8080), public_finding: against(9000) });
});
afterEach(() => vi.useRealTimers());

/** The hook with what is typed, which a test changes. */
function form(first: { port: string; protocol?: Protocol; publicPort?: string; hostname?: string; host?: Host }) {
    const typed = { protocol: 'http' as Protocol, publicPort: '', hostname: '', options, ...first };
    const draw = stage(() => usePortCheck(service, typed));
    draw();
    return {
        type: (change: Partial<typeof typed>) => {
            Object.assign(typed, change);
            return draw();
        },
        pause: async () => {
            await vi.advanceTimersByTimeAsync(500);
            return draw();
        },
    };
}
const asked = () =>
    vi.mocked(getJson).mock.calls.map(([url]) => Object.fromEntries(new URL(url, 'http://hub').searchParams));

test('asks once typing pauses, with the poll header', async () => {
    const { type, pause } = form({ port: '80' });
    await vi.advanceTimersByTimeAsync(400);
    type({ port: '8080' });
    await vi.advanceTimersByTimeAsync(400);
    expect(getJson).not.toHaveBeenCalled();

    expect((await pause()).finding).toEqual(against(8080));
    expect(getJson).toHaveBeenCalledExactlyOnceWith('/services/blog/port-checks?port=8080&protocol=http', {
        'X-Hub-Poll': '1',
    });
    // Its other half is filled in when the field is left: the same port, so the sentence stays.
    expect(type({ port: '8080:8080' }).finding).toEqual(against(8080));
    await pause();
    expect(getJson).toHaveBeenCalledOnce();
    expect(type({ port: '8081' }).finding).toBeNull();
});

test('nothing is asked about what is no port, or not the pair of the file', async () => {
    const { type, pause } = form({ port: '' });
    await pause();
    type({ port: '3000:81' });
    await pause();
    expect(getJson).not.toHaveBeenCalled();

    type({ port: '3000:80' });
    await pause();
    expect(asked()).toEqual([{ port: '3000', protocol: 'http' }]);
});

test('typing a host name leaves the finding of the service port', async () => {
    const { type, pause } = form({ port: '8080', protocol: 'tcp', hostname: 'db.lan' });
    expect((await pause()).public_finding).toEqual(against(9000));

    expect(type({ hostname: 'dbs.lan' })).toMatchObject({ finding: against(8080), public_finding: null });
    await pause();
    expect(asked().map(({ hostname }) => hostname)).toEqual(['db.lan', 'dbs.lan']);
});

test("a name that has only begun isn't sent", async () => {
    const { type, pause } = form({ port: '8080', protocol: 'tcp', hostname: 'db.la' });
    await pause();
    expect(asked()).toEqual([{ port: '8080', protocol: 'tcp' }]);

    type({ hostname: 'DB.lan' });
    await pause();
    expect(asked()[1]).toEqual({ port: '8080', protocol: 'tcp', hostname: 'db.lan' });
});

test('an answer for an older port is dropped', async () => {
    let answer: (check: PortCheck) => void = () => {};
    vi.mocked(getJson).mockReturnValueOnce(new Promise<PortCheck>((resolve) => (answer = resolve)));
    const { type, pause } = form({ port: '80' });
    await pause();
    type({ port: '8080' });
    answer({ finding: against(80), public_finding: null });
    await vi.advanceTimersByTimeAsync(0);

    expect(type({}).finding).toBeNull();
    expect(type({ port: '80' }).finding).toBeNull();
    type({ port: '8080' });
    expect((await pause()).finding).toEqual(against(8080));
});

test('the public port is asked about for TCP and UDP only', async () => {
    const { type, pause } = form({ port: '8080', publicPort: '9000', hostname: 'db.lan' });
    await pause();
    type({ protocol: 'udp' });
    await pause();
    expect(asked()).toEqual([
        { port: '8080', protocol: 'http' },
        { port: '8080', protocol: 'udp', public_port: '9000', hostname: 'db.lan' },
    ]);
});

test('an edited domain is asked about by its UUID, not by its name', async () => {
    const { pause } = form({ port: '8080', protocol: 'tcp', hostname: 'db.lan', host: { uuid: 'd1' } as Host });
    await pause();
    expect(asked()).toEqual([{ port: '8080', protocol: 'tcp', domain: 'd1' }]);
});

test('the public port of an outside route is asked about at the proxy that opens it', async () => {
    const typed = { protocol: 'tcp' as Protocol, target: '', publicPort: '', hostname: 'nas.lan', options };
    let proxy = 'p1';
    const draw = stage(() => useOutsidePortCheck(proxy, typed));
    const pause = async () => {
        draw();
        await vi.advanceTimersByTimeAsync(500);
        return draw();
    };
    // Nothing to go by yet, half a number, a name that has only begun, and a web route.
    await pause();
    typed.publicPort = '1e';
    await pause();
    typed.publicPort = '';
    Object.assign(typed, { target: '192.168.1.20:9000', hostname: 'na' });
    await pause();
    Object.assign(typed, { hostname: 'nas.lan', protocol: 'http' });
    await pause();
    expect(getJson).not.toHaveBeenCalled();

    typed.protocol = 'tcp';
    expect((await pause()).public_finding).toEqual(against(9000));
    proxy = 'p2';
    expect(draw().public_finding).toBeNull();
    typed.publicPort = '8080';
    await pause();
    const target = '192.168.1.20:9000';
    expect(asked()).toEqual([
        { protocol: 'tcp', target, hostname: 'nas.lan' },
        { protocol: 'tcp', target, public_port: '8080', hostname: 'nas.lan' },
    ]);
    expect(vi.mocked(getJson).mock.calls.at(-1)).toEqual([
        expect.stringMatching(/^\/proxies\/p2\/port-checks\?/),
        { 'X-Hub-Poll': '1' },
    ]);
});

test('a typed public port is judged before there is a target', async () => {
    const typed = { protocol: 'tcp' as Protocol, target: '', publicPort: '80', hostname: 'nas.lan', options };
    const draw = stage(() => useOutsidePortCheck('p1', typed));
    draw();
    await vi.advanceTimersByTimeAsync(500);
    expect(draw().public_finding).toEqual(against(9000));
});

test('half a number as public port asks nothing about it', async () => {
    const { type, pause } = form({ port: '8080', protocol: 'tcp', publicPort: '1e', hostname: 'db.lan' });
    expect(await pause()).toMatchObject({ finding: against(8080), public_finding: null });
    expect(asked()).toEqual([{ port: '8080', protocol: 'tcp' }]);

    type({ publicPort: '70000' });
    await pause();
    type({ publicPort: '1000' });
    expect((await pause()).public_finding).toEqual(against(9000));
});

test("an old answer doesn't come back before typing pauses", async () => {
    const { type, pause } = form({ port: '80' });
    expect(await pause()).toMatchObject({ finding: against(8080), is_checked: true });

    expect(type({ port: '808' })).toMatchObject({ finding: null, is_checked: false });
    expect(type({ port: '80' })).toMatchObject({ finding: null, is_checked: false });
    expect(await pause()).toMatchObject({ finding: against(8080), is_checked: true });

    type({ protocol: 'tcp', publicPort: '9000', hostname: 'db.lan' });
    expect((await pause()).public_finding).toEqual(against(9000));
    expect(type({ publicPort: '900' }).public_finding).toBeNull();
    expect(type({ publicPort: '9000' }).public_finding).toBeNull();
    expect((await pause()).public_finding).toEqual(against(9000));
});

test("an old answer about an outside route doesn't come back either", async () => {
    const route = { protocol: 'tcp' as Protocol, target: 'nas:9000', publicPort: '9000', hostname: 'nas.lan', options };
    const draw = stage(() => useOutsidePortCheck('p1', route));
    draw();
    await vi.advanceTimersByTimeAsync(500);
    expect(draw().public_finding).toEqual(against(9000));
    route.publicPort = '900';
    expect(draw().public_finding).toBeNull();
    route.publicPort = '9000';
    expect(draw().public_finding).toBeNull();
    await vi.advanceTimersByTimeAsync(500);
    expect(draw().public_finding).toEqual(against(9000));
});

test('a public port is about who opens it and where it leads, not about what the hub offers', () => {
    const typed = { port: '1883', hostname: 'game.lan', protocol: 'tcp' as Protocol };
    const { type } = form(typed);
    const { public_about } = type({ options: null as never });
    expect(type({ options }).public_about).toEqual(public_about);
    // Filled in when the field is left.
    expect(type({ port: '1883:1883' }).public_about).toEqual(public_about);
    expect(type({ port: '8084' }).public_about).toEqual({ ...public_about, leads_to: '8084' });
    expect(type({ protocol: 'udp' }).public_about.place).not.toBe(public_about.place);

    const route = { target: '127.0.0.1:1883', publicPort: '', hostname: 'game.lan', options };
    const [hub, vps] = ['p1', 'p2'].map(
        (proxy) => stage(() => useOutsidePortCheck(proxy, { ...route, protocol: 'tcp' }))().public_about,
    );
    expect(hub.leads_to).toBe(vps.leads_to);
    expect(hub.place).not.toBe(vps.place);
});
