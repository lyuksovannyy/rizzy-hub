import EntityName from '@/components/ui/EntityName';
import type { IconFallback } from '@/components/ui/EntityIcon';
import type { Owner } from '@/types/containers';

export const ownerLabel = (owner: Owner) =>
    owner.kind === 'removed' ? `${owner.name} (removed from the hub)` : owner.name;

const fallbacks: Record<Owner['kind'], IconFallback> = {
    service: 'services',
    database: 'databases',
    compose: 'containers',
    removed: 'containers',
    hub: 'grid',
};

/** The service, database or stack something is part of, linked when it has a page. */
export default function OwnerName({
    owner,
    label = ownerLabel(owner),
    linked = true,
}: {
    owner: Owner;
    /** More than its name, where two have the same one. */
    label?: string;
    /** Off where it stands inside a button. */
    linked?: boolean;
}) {
    return <EntityName name={label} look={owner} fallback={fallbacks[owner.kind]} href={linked ? owner.href : null} />;
}
