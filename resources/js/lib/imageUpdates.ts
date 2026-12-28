import { router } from '@inertiajs/react';

import type { RowAction } from '@/components/ui/list/DataList';
import { shortImage } from '@/lib/containers';
import type { ImageStanding } from '@/types/maintenance';

/** What to say of a state beyond its word; null when the word is enough. */
export function moreAbout({ state, detail, held_back, checked_at }: ImageStanding): string | null {
    if (checked_at === null) return 'Not checked since its last deploy';
    if (state === 'available' && held_back)
        return 'It did not work here or was rolled back. The hub waits for another.';
    return detail;
}

/** "Update now" for a container that has something newer to run, else null. */
export function updateAction({
    service,
    name,
    title,
    standing,
    busy = false,
    onStart,
    onFinish,
}: {
    /** The UUID of its service. */
    service: string;
    /** As the Compose file names it. */
    name: string;
    title: string;
    standing: ImageStanding | undefined;
    busy?: boolean;
    onStart?: () => void;
    onFinish?: () => void;
}): RowAction | null {
    if (standing?.state !== 'available') return null;
    const { image, version, detail, held_back, blocked } = standing;
    const what = version ? `Version ${version}` : `The newest ${image ? shortImage(image) : 'image'}`;

    return {
        label: 'Update now',
        icon: 'update',
        confirm: [
            `Update ${title}? ${what} is downloaded and replaces its container once the new one works. If it doesn't work, the old one goes on.`,
            'Changes you saved without deploying stay saved and do not go live.',
            held_back && 'This one did not work here before, or was rolled back.',
            !blocked && detail,
        ]
            .filter(Boolean)
            .join(' '),
        reason: blocked ? detail : busy ? 'Wait for the running operation to finish.' : null,
        onSelect: () =>
            router.post(
                `/services/${service}/image-updates`,
                { services: [name] },
                { preserveScroll: true, preserveState: true, async: true, onStart, onFinish },
            ),
    };
}
