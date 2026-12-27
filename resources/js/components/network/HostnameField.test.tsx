import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import HostnameField from './HostnameField';
import type { HostnameOptions } from './hostnames';

const options: HostnameOptions = {
    domains: [{ name: 'linky.you', cloudflare: true, active: true, remembered: false }],
    unread: [],
    claims: [],
    local_dns: true,
    serving: { public: { server: 'vps' }, lan: { server: 'nas' }, internal: { server: 'nas' } },
    ports: [],
    lacks_record: false,
};
const said = (value: string, props: Partial<Parameters<typeof HostnameField>[0]> = {}) =>
    renderToStaticMarkup(
        <HostnameField
            service={{ uuid: null, name: 'Blog', internal_host: null }}
            options={options}
            failed={false}
            value={value}
            onChange={() => {}}
            {...props}
        />,
    ).replace(/<[^>]+>/g, ' ');

test('says who can open a name only when the hub would take it', () => {
    expect(said('blog.linky.you')).toContain('Available on the internet. Served by the proxy on vps.');
    for (const name of ['something.com', 'something.in', 'something.li', 'web.h']) {
        expect(said(name), name).toContain(`${name} is not under a domain you added.`);
        expect(said(name), name).not.toContain('Available');
    }
    expect(said('blog')).toContain('blog has no ending yet.');
});

test('never says that the internet reaches a proxy without a public address', () => {
    const problem = 'Hub has no public address, so the internet can’t reach this name.';
    const servedBy = { public: { problem }, lan: { server: 'Hub', on_lan: true }, internal: { server: 'Hub' } };
    expect(said('nas.plain.net', { anyDomain: true, servedBy })).toContain(problem);
    expect(said('nas.plain.net', { anyDomain: true, servedBy })).not.toContain('Available');
    expect(said('nas.lan', { anyDomain: true, servedBy })).toContain('Served by the proxy on Hub.');
});
