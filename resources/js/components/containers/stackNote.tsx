import Status from '@/components/ui/Status';
import type { Owner } from '@/types/containers';

/** Containers with these need a look: they lead the list, and their stack's header says so. */
export const troubled = ['dead', 'failed', 'unhealthy', 'missing', 'restarting'];

/** What a stack's header says about it. Null when there is nothing to say, or the header would keep a line for it. */
export function stackNote(owner: Owner | undefined, statuses: string[]) {
    const counts = troubled
        .map((status) => ({ status, count: statuses.filter((other) => other === status).length }))
        .filter(({ count }) => count > 0);
    const isLooseProject = owner?.kind === 'compose' && !owner.href;
    if (counts.length === 0 && !isLooseProject) return null;

    return (
        <span className="inline-flex flex-wrap items-center gap-x-4 gap-y-1">
            {counts.map(({ status, count }) => (
                <Status key={status} value={status} detail={String(count)} />
            ))}
            {isLooseProject && 'Compose project'}
        </span>
    );
}
