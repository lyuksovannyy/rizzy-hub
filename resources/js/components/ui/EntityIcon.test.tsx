import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import ContainerName from '@/components/containers/ContainerName';
import EntityIcon from '@/components/ui/EntityIcon';
import EntityName from '@/components/ui/EntityName';
import type { Display } from '@/types/look';

const drawn = (icon: string | null) => renderToStaticMarkup(<EntityIcon icon={icon} fallback="projects" />);
const text = (html: string) => html.replaceAll(/<[^>]*>/g, '');

test('an icon that is missing or unknown leaves the fallback', () => {
    const fallback = drawn(null);
    expect(fallback).toContain('rune-icon');
    for (const icon of [
        '',
        'constructor',
        'noSuchIcon',
        'brand:no-such-brand',
        'repo:icon.png',
        'javascript:alert(1)',
    ]) {
        expect(drawn(icon), icon).toBe(fallback);
    }
    expect(drawn('star')).not.toBe(fallback);
});

test('a picture is loaded late and without saying from where', () => {
    for (const src of ['https://example.com/a.png', '/container-icons/1f/web?v=ab']) {
        const html = drawn(src);
        expect(html).toContain(`src="${src}"`);
        expect(html).toMatch(/referrerPolicy="no-referrer"/i);
        expect(html).toContain('loading="lazy"');
        expect(html).toContain('aria-hidden="true"');
    }
});

test('a name wears its colour, and the plain one without', () => {
    const named = (color: 'teal' | null) =>
        renderToStaticMarkup(<EntityName name="NAS" look={{ icon: null, color }} fallback="servers" />);
    expect(named('teal').match(/text-hue-teal/g)).toHaveLength(2);
    expect(named(null)).toContain('text-fg"');
    expect(text(named('teal'))).toBe('NAS');
});

test('a container keeps its raw name in sight', () => {
    const display = { name: 'Wiki', icon: null };
    const two = renderToStaticMarkup(<ContainerName name="wiki-ab12cd-web" display={display} />);
    expect(text(two)).toBe('Wikiwiki-ab12cd-web');
    const one = renderToStaticMarkup(<ContainerName name="wiki-ab12cd-web" display={display} lines="one" />);
    expect(text(one)).toBe('Wiki');
    expect(one).toContain('title="wiki-ab12cd-web"');
    expect(text(renderToStaticMarkup(<ContainerName name="web" />))).toBe('web');
});

test('a container whose icon cannot be drawn wears the logo of what it runs', () => {
    const drawnWith = (display: Display) => renderToStaticMarkup(<ContainerName name="db" display={display} />);
    const plain = drawnWith({ name: null, icon: null });
    const withLogo = drawnWith({ name: null, icon: 'repo:gone.png', logo: 'brand:postgresql' });
    expect(withLogo).toBe(drawnWith({ name: null, icon: 'brand:postgresql', logo: 'brand:postgresql' }));
    expect(withLogo).not.toBe(plain);
});
