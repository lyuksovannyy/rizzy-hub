import type { ReactNode } from 'react';

import LiveStatus from '@/components/services/LiveStatus';
import MachineName from '@/components/servers/MachineName';
import Breakable from '@/components/ui/Breakable';
import EntityIcon from '@/components/ui/EntityIcon';
import ListCard from '@/components/ui/list/ListCard';
import Status from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import { needsAttention } from '@/lib/backups';
import { colorClass } from '@/lib/entityIcon';
import { cn } from '@/lib/utils';
import type { ServiceRow } from '@/types/inventories';

/** A service in the grid: how it is, where it answers, where it runs and when it was last deployed. */
export default function ServiceCard({
    service,
    actions,
    pending,
    showMachine,
}: {
    service: ServiceRow;
    actions: ReactNode;
    /** What was just asked of it, as a status. */
    pending: string | null;
    /** Not when the group's header names the machine. */
    showMachine: boolean;
}) {
    const { name, icon, color, summary, address, last_deploy, backup } = service;

    return (
        <ListCard
            icon={<EntityIcon icon={icon} color={color} fallback="services" size={20} />}
            title={<span className={cn(color && colorClass[color])}>{name}</span>}
            href={`/services/${service.uuid}`}
            actions={actions}
            footer={
                (showMachine || service.blank || last_deploy) && (
                    <div className="tap-links flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-fg-muted">
                        {showMachine && <MachineName server={service.server} />}
                        {service.blank && <span>No Compose file yet</span>}
                        {last_deploy && (
                            <span className={cn('flex flex-wrap items-center gap-x-2', showMachine && 'ml-auto')}>
                                <span className="whitespace-nowrap">
                                    Last deploy <Time value={last_deploy.at} />
                                </span>
                                {/* A failed one may have left a service that is fine, and the other way round. */}
                                {!['succeeded', service.status].includes(last_deploy.status) && (
                                    <Status value={last_deploy.status} kind="job" />
                                )}
                            </span>
                        )}
                    </div>
                )
            }
        >
            {pending ? (
                <div role="status">
                    <Status value={pending} variant="badge" />
                </div>
            ) : (
                <div>
                    <LiveStatus status={service.status} seen={service.seen} />
                </div>
            )}
            {backup && needsAttention(backup.standing) && (
                <div>
                    <p className="flex flex-wrap items-center gap-x-1.5 text-fg-muted">
                        Backups: <Status value={backup.standing} detail={backup.detail ?? undefined} />
                    </p>
                    {backup.reason && (
                        <p className="line-clamp-2 text-xs wrap-anywhere text-fg-muted" title={backup.reason}>
                            {backup.reason}
                        </p>
                    )}
                </div>
            )}
            {summary && (
                <p className="line-clamp-2 wrap-anywhere text-fg-muted" title={summary}>
                    {summary}
                </p>
            )}
            {address && (
                // Clear of the machine's name in the last line, which a finger must hit as well.
                <p className={cn('tap-links', showMachine && service.server && 'pointer-coarse:mb-4')}>
                    <a
                        href={`https://${address}`}
                        target="_blank"
                        rel="noreferrer"
                        className="z-1 font-mono text-xs text-accent-ink hover:underline"
                    >
                        <Breakable>{address}</Breakable>
                        <span className="sr-only"> (opens in a new tab)</span>
                    </a>
                </p>
            )}
        </ListCard>
    );
}
