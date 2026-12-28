import { describe, expect, test } from 'vite-plus/test';

import { beyondCertificate, cloudflareFor, domainFor, labelFor, problemWith, suggest } from './hostnames';
import type { AddedDomain, HostnameOptions } from './hostnames';

const domain = (name: string, rest: Partial<AddedDomain> = {}): AddedDomain => ({
    name,
    cloudflare: true,
    active: true,
    remembered: false,
    ...rest,
});
const options = (rest: Partial<HostnameOptions> = {}): HostnameOptions => ({
    domains: [domain('linky.you')],
    unread: [],
    claims: [],
    local_dns: true,
    serving: null,
    ports: [],
    lacks_record: false,
    ...rest,
});
const blog = { uuid: 'blog', name: 'My Blog', internal_host: 'lab-my-blog-a1b2c3.internal' };
const names = (typed: string, given = options(), rules = {}) =>
    suggest(typed, given, blog, rules).map(({ hostname }) => hostname);

describe('suggest', () => {
    test('puts every ending after what is typed', () => {
        expect(names('examplepage')).toEqual([
            'examplepage.linky.you',
            'examplepage.lan',
            'examplepage.home',
            'examplepage.internal',
        ]);
        expect(names('sub.examplepage')).toEqual([
            'sub.examplepage.linky.you',
            'sub.examplepage.lan',
            'sub.examplepage.home',
            'sub.examplepage.internal',
        ]);
    });

    test('offers the domains bare and the name of the service before anything is typed', () => {
        expect(names('')).toEqual([
            'linky.you',
            'my-blog.linky.you',
            'my-blog.lan',
            'my-blog.home',
            'my-blog.internal',
            'lab-my-blog-a1b2c3.internal',
        ]);
    });

    test('offers a domain that begins with what is typed', () => {
        expect(names('lin')[0]).toBe('linky.you');
        expect(names('linky.you')).toEqual(['linky.you']);
    });

    test('finishes an ending that has begun', () => {
        expect(names('examplepage.li')).toEqual(['examplepage.linky.you']);
        expect(names('examplepage.linky.y')).toEqual(['examplepage.linky.you']);
        expect(names('web.l')).toEqual(['web.linky.you', 'web.lan']);
        expect(names('web.')).toEqual(['web.linky.you', 'web.lan', 'web.home', 'web.internal']);
        expect(names('.lan')).toEqual(['my-blog.lan']);
    });

    test('takes a finished name as it is, in any case', () => {
        expect(names('Web.Linky.You')).toEqual(['web.linky.you']);
        expect(names('nas.lan')).toEqual(['nas.lan']);
        // It may still become the longer one.
        expect(names('web.example.co', options({ domains: [domain('example.co'), domain('example.com')] }))).toEqual([
            'web.example.co',
            'web.example.com',
        ]);
    });

    test('knows a domain inside a domain', () => {
        const nested = options({ domains: [domain('linky.you'), domain('lab.linky.you')] });
        expect(names('web.lab', nested)).toEqual(['web.lab.linky.you']);
        expect(names('web.lab.linky.you', nested)).toEqual(['web.lab.linky.you']);
        expect(domainFor('web.lab.linky.you', nested.domains)?.name).toBe('lab.linky.you');
        expect(domainFor('notlinky.you', nested.domains)).toBeNull();
    });

    test('never offers a local ending bare, a name that can’t exist, or .internal where it can’t be had', () => {
        expect(names('lan')).not.toContain('lan');
        expect(names('my page')).toEqual([]);
        expect(names('page', options(), { internal: false })).toEqual(['page.linky.you', 'page.lan', 'page.home']);
        expect(names('', options(), { internal: false })).not.toContain(blog.internal_host);
    });

    test('offers every added domain, however many there are', () => {
        const many = options({ domains: Array.from({ length: 12 }, (_, index) => domain(`d${index}.example`)) });
        for (const { name } of many.domains) {
            expect(names('', many)).toContain(name);
            expect(names('page', many)).toContain(`page.${name}`);
        }
    });

    test('says who has a name, and lets nobody else pick it', () => {
        const claimed = options({
            claims: [
                { hostname: 'page.linky.you', protocol: 'tcp', holder: 'Wiki', service: 'wiki' },
                { hostname: 'page.lan', protocol: 'http', holder: 'My Blog', service: 'blog' },
                { hostname: 'page.home', protocol: 'http', holder: 'an outside route', service: null },
                { hostname: blog.internal_host, protocol: null, holder: 'My Blog', service: 'blog' },
            ],
        });
        const [wiki, own, outside] = suggest('page', claimed, blog);
        expect(wiki).toMatchObject({ holder: 'Wiki', own: false, taken: true });
        expect(own).toMatchObject({ holder: null, own: true, taken: true });
        expect(outside).toMatchObject({ holder: 'an outside route', taken: true });
        // Another port of a name the service has is fine, and so is the name the hub keeps for it.
        expect(suggest('page', claimed, blog, { protocol: 'tcp' })[1].taken).toBe(false);
        expect(suggest('', claimed, blog).at(-1)).toMatchObject({ own: false, taken: false });
        // An outside route may add a port to a name of outside routes, but not to a service's.
        const route = suggest('page', claimed, { uuid: null, name: '', internal_host: null }, { anyDomain: true });
        expect(route.map(({ taken }) => taken)).toEqual([true, true, false, false]);
    });
});

describe('problemWith', () => {
    test('refuses a name outside the added and local domains', () => {
        expect(problemWith('something.com', options(), blog)).toBe(
            'something.com is not under a domain you added. Use linky.you, or a name ending in .lan, .home or .internal.',
        );
        expect(problemWith('something.com', options({ domains: [] }), blog)).toMatch(/^No domain is added yet\./);
        const away = options({ domains: [], unread: [{ account: 'Main', remembered: false, refused: false }] });
        expect(problemWith('something.com', away, blog)).toBe(
            'Could not check something.com: Main did not answer. Try again.',
        );
        const refused = { ...away, unread: [{ account: 'Main', remembered: false, refused: true }] };
        expect(problemWith('something.com', refused, blog)).toMatch(/Main refused the hub's token\. Connect it again/);
        expect(problemWith('something.com', options(), blog, { anyDomain: true })).toBeNull();
    });

    test('keeps the names the engines give the machine itself', () => {
        for (const typed of ['host.containers.internal', 'host.docker.internal']) {
            expect(problemWith(typed, options(), blog)).toMatch(/means the machine itself/);
            expect(problemWith(typed, options(), blog, { anyDomain: true })).toMatch(/means the machine itself/);
            expect(names(typed)).toEqual([]);
        }
        expect(problemWith('mydocker.internal', options(), blog)).toBeNull();
    });

    test('has nothing against a good name or an unfinished one', () => {
        for (const typed of [
            '',
            'page',
            'page.',
            'page.li',
            'sub.examplepage',
            'page.linky.you',
            'Page.LAN.',
            'linky.you',
            'x.internal',
        ]) {
            expect(problemWith(typed, options(), blog), typed).toBeNull();
        }
    });

    test('refuses an ending that has only begun once nobody is typing', () => {
        for (const typed of ['something.in', 'something.li', 'something.la', 'web.h', 'sub.examplepage']) {
            expect(problemWith(typed, options(), blog), typed).toBeNull();
            expect(problemWith(typed, options(), blog, { finished: true }), typed).toMatch(
                /is not under a domain you added/,
            );
        }
        expect(problemWith('page.', options(), blog, { finished: true })).toMatch(/^page has no ending yet\./);
        for (const typed of ['', 'page.linky.you', 'page.lan', 'x.internal']) {
            expect(problemWith(typed, options(), blog, { finished: true }), typed).toBeNull();
        }
        expect(problemWith('something.in', options(), blog, { anyDomain: true, finished: true })).toBeNull();
    });

    test('says what else is wrong', () => {
        expect(problemWith('my page.lan', options(), blog)).toMatch(/^Use letters, digits and dashes/);
        expect(problemWith('nas.home.arpa', options(), blog)).toMatch(/^Use \.lan or \.home/);
        expect(problemWith('x.internal', options(), blog, { internal: false })).toMatch(/itself\. Use a name ending/);
        const claimed = options({
            claims: [
                { hostname: 'a.lan', protocol: 'http', holder: 'an outside route', service: null },
                { hostname: 'b.lan', protocol: 'http', holder: 'My Blog', service: 'blog' },
            ],
        });
        expect(problemWith('a.lan', claimed, blog)).toBe('An outside route already uses a.lan.');
        expect(problemWith('b.lan', claimed, blog)).toBe('b.lan already answers on HTTPS.');
        expect(problemWith('b.lan', claimed, blog, { protocol: 'tcp' })).toBeNull();
    });
});

describe('cloudflareFor', () => {
    const reason = (...args: Parameters<typeof cloudflareFor>) => {
        const found = cloudflareFor(...args);
        return found?.state === 'blocked' ? found.reason : found;
    };

    test('is there only for names in a domain of a Cloudflare account', () => {
        expect(cloudflareFor('web.linky.you', 'http', options())).toEqual({ state: 'ready' });
        for (const name of ['web.lan', 'web.home', 'web.internal', 'web', '', 'web.example.net']) {
            expect(cloudflareFor(name, 'http', options()), name).toBeNull();
        }
        expect(cloudflareFor('web.linky.you', 'http', null)).toBeNull();
        const elsewhere = options({ domains: [domain('linky.you', { cloudflare: false })] });
        expect(cloudflareFor('web.linky.you', 'http', elsewhere)).toBeNull();
    });

    test('says why it can’t be used', () => {
        expect(reason('web.linky.you', 'tcp', options())).toMatch(/only web traffic/);
        expect(reason('web.linky.you', 'udp', options())).toMatch(/only web traffic/);
        expect(reason('web.linky.you', 'http', options(), { records: [] })).toMatch(/record yourself/);
        expect(cloudflareFor('web.linky.you', 'http', options(), { records: ['A web'] })).toEqual({ state: 'ready' });
        const lacking = options({ lacks_record: true });
        expect(cloudflareFor('web.linky.you', 'http', lacking, { records: [] })).toEqual({ state: 'ready' });
        const pending = options({ domains: [domain('linky.you', { active: false })] });
        expect(reason('web.linky.you', 'http', pending)).toMatch(/^linky\.you doesn’t use/);
        const away = options({
            domains: [domain('linky.you', { remembered: true })],
            unread: [{ account: 'Main', remembered: true, refused: false }],
        });
        expect(reason('web.linky.you', 'http', away)).toMatch(/^Main does not answer/);
        expect(reason('web.linky.you', 'http', away, { records: [] })).toMatch(/^Main does not answer/);
        const refused = { ...away, unread: [{ account: 'Main', remembered: true, refused: true }] };
        expect(reason('web.linky.you', 'http', refused)).toMatch(/^Main refuses the hub’s token/);
    });

    test('knows how deep the free certificate reaches', () => {
        const { domains } = options();
        expect(beyondCertificate('linky.you', domains)).toBeNull();
        expect(beyondCertificate('web.linky.you', domains)).toBeNull();
        expect(beyondCertificate('a.web.linky.you', domains)).toBe('linky.you');
    });
});

test('a service lends its name to its first host name', () => {
    expect(labelFor('Status page (old)')).toBe('status-page-old');
    expect(labelFor('Café')).toBe('cafe');
    expect(labelFor('Резервное копирование')).toBe('');
});
