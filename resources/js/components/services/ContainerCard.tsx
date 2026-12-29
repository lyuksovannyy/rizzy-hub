import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import Breakable from '@/components/ui/Breakable';
import EntityIcon from '@/components/ui/EntityIcon';
import ListCard from '@/components/ui/list/ListCard';
import Skeleton from '@/components/ui/Skeleton';
import Status from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { portNumbers, shortImage } from '@/lib/containers';
import { moreAbout } from '@/lib/imageUpdates';
import type { ServiceContainer } from '@/types';
import type { ImageStanding } from '@/types/maintenance';

/** A container the saved file promises, until its machine has answered. */
export type ContainerRow = ServiceContainer & { waiting?: boolean };

/** On its own service's page a container goes by its Compose service; the raw name stands under it. */
export const titleOf = ({ name, service, display }: ContainerRow) => display.name || service || name;

export const isUp = ({ status }: ContainerRow) => ['running', 'starting', 'unhealthy'].includes(status);

/** One container: how it is, since when, and what it runs. The whole card opens its log. */
export default function ContainerCard({
    container,
    standing,
    pending,
    href,
    actions,
}: {
    container: ContainerRow;
    /** How its image stands, when it asks for newer ones. */
    standing?: ImageStanding;
    /** What was just asked of it, as a status. */
    pending?: string | null;
    href: string;
    actions: ReactNode;
}) {
    const { name, display, status, status_detail, reason, has_check, started, image, ports } = container;
    const title = titleOf(container);

    return (
        <ListCard
            icon={<EntityIcon icon={display.icon} fallback={display.logo ?? 'containers'} size={20} />}
            title={title}
            subtitle={
                title !== name && (
                    <span className="font-mono">
                        <Breakable>{name}</Breakable>
                    </span>
                )
            }
            href={href}
            actions={actions}
        >
            {container.waiting ? (
                <div className="space-y-2">
                    <Skeleton className="h-5 w-24" />
                    <Skeleton className="h-4 w-40" />
                    <Skeleton className="h-4 w-52 max-w-full" />
                </div>
            ) : (
                // Over the title's stretched link, so that what hovers here can say more, and leads to the same place.
                <Link href={href} tabIndex={-1} className="relative flex flex-1 flex-col gap-2">
                    <span className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
                        <Status
                            value={pending ?? status}
                            detail={
                                pending
                                    ? undefined
                                    : (status_detail ?? (status === 'running' && !has_check ? 'no check' : undefined))
                            }
                            hint={
                                status === 'running' && !has_check
                                    ? 'It has no health check, so the hub can only tell that it runs'
                                    : undefined
                            }
                        />
                        {isUp(container) && started && (
                            <span className="text-xs text-fg-muted">
                                Started <Time value={started} />
                            </span>
                        )}
                    </span>
                    {standing?.state === 'available' && (
                        <Status
                            value="available"
                            detail={standing.version ?? undefined}
                            hint={moreAbout(standing) ?? undefined}
                        />
                    )}
                    {reason && (
                        <span className="line-clamp-2 text-xs wrap-anywhere text-fg-muted" title={reason}>
                            {reason}
                        </span>
                    )}
                    <span className="mt-auto flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 font-mono text-xs text-fg-muted">
                        <span title={image}>
                            <Breakable>{shortImage(image)}</Breakable>
                        </span>
                        {ports.length > 0 && (
                            <span className="font-sans" title={ports.join('\n')}>
                                {ports.length > 1 ? 'Ports ' : 'Port '}
                                <span className="font-mono">{portNumbers(ports).join(', ')}</span>
                            </span>
                        )}
                    </span>
                </Link>
            )}
        </ListCard>
    );
}
