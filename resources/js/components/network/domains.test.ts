import { describe, expect, test } from 'vite-plus/test';

import { domainOf, hostsWhere, OTHER } from './domains';

describe('domainOf', () => {
    const zones = ['example.com', 'lab.example.com', 'example.co.uk'];

    test('files a name under the longest zone that holds it', () => {
        expect(domainOf('example.com', zones)).toBe('example.com');
        expect(domainOf('Web.Example.com', zones)).toBe('example.com');
        expect(domainOf('a.lab.example.com', zones)).toBe('lab.example.com');
        expect(domainOf('shop.example.co.uk', zones)).toBe('example.co.uk');
    });

    test('files local names under their ending', () => {
        expect(domainOf('nas.lan', zones)).toBe('.lan');
        expect(domainOf('paper.home')).toBe('.home');
        expect(domainOf('blog-3f9a1c.internal')).toBe('.internal');
    });

    test('never guesses a domain no account holds', () => {
        expect(domainOf('notexample.com', zones)).toBe(OTHER);
        expect(domainOf('www.example.net', zones)).toBe(OTHER);
        expect(domainOf('www.example.com')).toBe(OTHER);
    });
});

test('a hosts link survives commas in the name', () => {
    const query = new URL(hostsWhere('proxy', 'home, old'), 'https://hub').searchParams;
    expect(query.get('hosts.f.proxy')).toBe('home%2C old');
});
