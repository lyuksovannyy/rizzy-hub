import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import { stackNote } from '@/components/containers/stackNote';
import GroupHeader from '@/components/ui/list/GroupHeader';
import type { Owner } from '@/types/containers';

const owner = (kind: Owner['kind'], href: string | null) => ({ kind, href, key: 'blog', name: 'Blog' }) as Owner;
const header = (detail: ReturnType<typeof stackNote>) =>
    renderToStaticMarkup(
        <GroupHeader
            group={{ key: 'blog', label: 'Blog', count: 1, page: 1, collapsed: false }}
            continued={false}
            detail={detail}
            onFold={() => {}}
        />,
    );

test('a stack that is well keeps no empty line under its name', () => {
    expect(stackNote(owner('service', '/services/blog'), ['running'])).toBeNull();
    expect(header(stackNote(owner('service', '/services/blog'), []))).toBe(header(null));
});

test('a stack’s note counts what needs a look, the worst first, and names a project without a page', () => {
    const note = header(stackNote(owner('compose', null), ['unhealthy', 'failed', 'running', 'failed']));
    expect(note.replaceAll(/<[^>]*>/g, ' ').replaceAll(/\s+/g, ' ')).toMatch(
        /Failed.*2.*Unhealthy.*1.*Compose project/,
    );
});
