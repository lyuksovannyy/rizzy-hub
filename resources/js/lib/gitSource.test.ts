import { expect, test } from 'vite-plus/test';

import { askable, fileUrl, isFilePath, shortAddress } from '@/lib/gitSource';

test('a repository is asked once its name or address is whole', () => {
    const of = (provider: string, typed: string) => askable({ provider, repository: typed, url: typed });

    expect(of('', 'https://github.com/me/blog')).toBe('git_url=https%3A%2F%2Fgithub.com%2Fme%2Fblog');
    expect(of('', 'https://github.com/')).toBeNull();
    expect(of('', 'me/blog')).toBeNull();
    expect(of('a1', 'me/blog')).toBe('git_provider=a1&repository=me%2Fblog');
    expect(of('a1', 'https://git.home.lan/me/blog')).toContain('repository=https');
    expect(of('a1', 'me/')).toBeNull();
    expect(of('a1', 'blog')).toBeNull();
});

test('a path stays inside the repository', () => {
    for (const path of ['compose.yaml', 'web/nginx.conf', '.env.example']) expect(isFilePath(path)).toBe(true);
    for (const path of ['', '/etc/passwd', '../x', 'a/../b', 'a//b', 'a b', 'web/', './x']) {
        expect(isFilePath(path)).toBe(false);
    }
    expect(fileUrl('u1', 'app/a b#c')).toBe('/services/u1/files/app/a%20b%23c');
});

test('an address is shortened to what tells it apart', () => {
    expect(shortAddress('https://github.com/me/blog.git')).toBe('github.com/me/blog');
});
