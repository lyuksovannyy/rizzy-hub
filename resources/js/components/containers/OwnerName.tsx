import { Link } from '@inertiajs/react';

import type { Owner } from '@/types/containers';

export const ownerLabel = (owner: Owner) =>
    owner.kind === 'removed' ? `${owner.name} (removed from the hub)` : owner.name;

/** The service, database or stack something is part of, linked when it has a page. */
export default function OwnerName({ owner }: { owner: Owner }) {
    return owner.href ? (
        <Link href={owner.href} className="text-accent-ink hover:underline">
            {owner.name}
        </Link>
    ) : (
        ownerLabel(owner)
    );
}
