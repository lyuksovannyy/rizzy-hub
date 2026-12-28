import { expect, test, vi } from 'vite-plus/test';

import { FileNameDialog } from '@/components/containers/VolumeFileDialogs';
import { elementsIn, stage } from '@/test/stage';

const { post } = vi.hoisted(() => ({ post: vi.fn() }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/test/stage')).hooks,
}));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<object>()),
    useForm: (data: object) => ({ data, errors: {}, processing: false, transform: () => {}, setData: () => {}, post }),
}));

test('a file counts as made only when the hub did not ask for full access instead', () => {
    const onCreated = vi.fn();
    const onClose = vi.fn();
    const drawn = stage(() =>
        FileNameDialog({ action: '/files', folder: '', kind: 'file', current: undefined, onCreated, onClose }),
    )();
    elementsIn(drawn)
        .find(({ type }) => type === 'form')!
        .props.onSubmit({ preventDefault: () => {} });
    const { onSuccess } = post.mock.calls[0][1];

    onSuccess({ component: 'Locked' });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onCreated).not.toHaveBeenCalled();
    onSuccess({ component: 'Containers/VolumeFiles' });
    expect(onCreated).toHaveBeenCalledTimes(1);
});
