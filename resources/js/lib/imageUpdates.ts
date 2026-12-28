import { router } from '@inertiajs/react';

import type { RowAction } from '@/components/ui/list/DataList';
import { confirm } from '@/lib/confirm';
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
    const { image, version, detail, held_back, blocked, loses } = standing;
    const what = version ? `Version ${version}` : `The newest ${image ? shortImage(image) : 'image'}`;
    const question = [
        `Update ${title}?`,
        loses &&
            `This deletes the data at ${loses}: its volume has no name, so it goes with the old container. Copy what you need first: it is listed under Containers, Volumes.`,
        `${what} is downloaded and replaces its container once the new one works. If it doesn't work, the old one goes on${loses ? ' with its data' : ''}.`,
        'Changes you saved without deploying stay saved and do not go live.',
        held_back && 'This one did not work here before, or was rolled back.',
        !blocked && !loses && detail,
    ]
        .filter(Boolean)
        .join(' ');
    const update = () =>
        router.post(
            `/services/${service}/image-updates`,
            { services: [name], accepts_loss: loses !== null },
            { preserveScroll: true, preserveState: true, async: true, onStart, onFinish },
        );

    return {
        label: 'Update now',
        icon: 'update',
        reason: blocked ? detail : busy ? 'Wait for the running operation to finish.' : null,
        ...(loses
            ? {
                  onSelect: async () => {
                      if (await confirm(question, { action: 'Update and delete it', wait: 8 })) update();
                  },
              }
            : { confirm: question, onSelect: update }),
    };
}
