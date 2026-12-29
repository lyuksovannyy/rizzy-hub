import { expect, test } from 'vite-plus/test';

import { appHits, pages, search, summaryThatAnswers } from './search';
import type { Hit } from './search';

const hit = (title: string, sub: string): Hit => ({ title, sub, href: `/${title}`, icon: 'containers' });
const titles = (hits: Hit[], text: string, most = 8) => search(hits, text, most).map(({ title }) => title);

test('a name that starts with the words comes before one that holds them', () => {
    const hits = [hit('my-git', 'Service · Tools'), hit('legit', 'Service'), hit('git.example.com', 'Host · Forgejo')];
    expect(titles(hits, 'Git')).toEqual(['git.example.com', 'my-git', 'legit']);
    expect(titles(hits, 'git', 1)).toEqual(['git.example.com']);
    expect(titles([...hits, hit('Git', 'Page')], 'git', 1)).toEqual(['Git']);
});

test('what a thing is, where it is and what else it is called find it too', () => {
    expect(titles([hit('web', 'Service · Website'), hit('web', 'Service · Blog')], 'web blog')).toHaveLength(1);
    expect(titles(pages, 't3')).toEqual(['T3 Code']);
    expect(titles(pages, 'single sign')).toEqual(['Single sign-on']);
    expect(titles(pages, 'sso')).toEqual(['Single sign-on']);
    // The catalog was called Apps.
    expect(titles(pages, 'apps')).toEqual(['Supported services']);
    expect(titles(pages, 'supported')).toEqual(['Supported services']);
    expect(titles(pages, '  ')).toEqual([]);
});

test('a page is found by its former name as by its name, where only names count too', () => {
    const named = (text: string) => search([hit('Installed apps', 'Project'), ...pages], text, 6, true);
    expect(named('apps').map(({ title }) => title)).toEqual(['Supported services', 'Installed apps']);
    expect(named('app')[0].href).toBe('/apps');
    expect(named('catalog')).toEqual([]);
    expect(titles(pages, 'apps catalog')).toEqual(['Supported services']);
});

test('two entries of one name and address are one result, and other addresses stay', () => {
    const app = appHits([{ key: 't3code', name: 'T3 Code' }]);
    expect(titles([...pages, ...app], 't3 code')).toEqual(['T3 Code']);
    expect(titles([...pages, ...app], 'app t3')).toEqual(['T3 Code']);
    const web = (href: string) => ({ ...hit('web', 'Service'), href });
    expect(search([web('/a'), web('/b'), web('/a')], 'web', 2).map(({ href }) => href)).toEqual(['/a', '/b']);
});

test('a summary is shown when only it holds what was typed', () => {
    const wiki = { ...hit('Wiki', 'Service · Lab'), summary: 'Zanzibar recipes' };
    expect(titles([wiki], 'recipes lab')).toEqual(['Wiki']);
    expect(summaryThatAnswers(wiki, ' ZANZIBAR ')).toBe('Zanzibar recipes');
    expect(summaryThatAnswers(wiki, 'recipes lab')).toBe('Zanzibar recipes');
    expect(summaryThatAnswers(wiki, 'wiki lab')).toBeNull();
    expect(summaryThatAnswers(hit('Wiki', 'Service'), 'recipes')).toBeNull();
});
