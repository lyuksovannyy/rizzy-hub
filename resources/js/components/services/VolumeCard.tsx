import type { ReactNode } from 'react';

import ContainerName from '@/components/containers/ContainerName';
import type { BackupState } from '@/components/services/DatabasesBlock';
import Breakable from '@/components/ui/Breakable';
import Icon from '@/components/ui/Icon';
import ListCard from '@/components/ui/list/ListCard';
import { cn } from '@/lib/utils';
import type { ServiceVolume } from '@/lib/serviceVolumes';

/** What kind it is, what becomes of its data, and whether that needs a look. */
function fate(
    { kind, declared }: ServiceVolume,
    backups: BackupState,
    fileRead: boolean,
): { text: string; warns: boolean } {
    if (kind === 'unnamed') {
        return {
            text: 'Deleted with its container. Name it under volumes in the Compose file to keep it.',
            warns: true,
        };
    }
    if (!declared && fileRead) return { text: 'Not in the saved Compose file any more', warns: true };
    if (kind === 'named') {
        if (backups === 'off') return { text: 'Backups of this service are off', warns: false };
        if (backups === 'nowhere') return { text: 'Backups have nowhere to go', warns: true };
        return { text: fileRead ? 'Backed up with the service' : "The Compose file can't be read", warns: false };
    }
    return { text: kind === 'bind' ? 'Host path, not backed up' : 'Shared, not backed up', warns: true };
}

/** One volume with every container that mounts it, and where. */
export default function VolumeCard({
    volume,
    backups,
    fileRead,
    href,
    logs,
    actions,
}: {
    volume: ServiceVolume;
    backups: BackupState;
    /** Whether the saved Compose file could be read. If not, nobody knows what it declares. */
    fileRead: boolean;
    /** Its files; null for a path on the machine, and before the first deploy. */
    href: string | null;
    /** Where a container's log is. */
    logs: (container: string) => string;
    actions: ReactNode;
}) {
    const { source, name, kind, users } = volume;
    const { text, warns } = fate(volume, backups, fileRead);

    return (
        <ListCard
            icon={<Icon name="volumes" size={20} />}
            title={
                kind === 'unnamed' ? (
                    'Unnamed volume'
                ) : (
                    <span className={cn(kind === 'bind' && 'font-mono text-sm')}>
                        <Breakable>{name}</Breakable>
                    </span>
                )
            }
            subtitle={
                name !== source || kind === 'unnamed' ? (
                    <span className="font-mono" title={source}>
                        {kind === 'unnamed' ? `${source.slice(0, 12)}…` : <Breakable>{source}</Breakable>}
                    </span>
                ) : null
            }
            href={href}
            actions={actions}
            footer={<p className={cn('text-xs', warns ? 'text-warning' : 'text-fg-muted')}>{text}</p>}
        >
            <div className="space-y-1">
                <p className="text-xs text-fg-muted">Used by</p>
                <ul className="tap-links tap-lines grid grid-cols-1 gap-y-1">
                    {users.map(({ service, display, target, container, found }) => (
                        <li
                            key={`${service}:${target}`}
                            className="flex flex-wrap items-center justify-between gap-x-3"
                        >
                            <ContainerName
                                name={container}
                                display={{ ...display, name: display.name || service }}
                                href={found ? logs(container) : null}
                                lines="one"
                            />
                            <span className="font-mono text-xs text-fg-muted">
                                <Breakable>{target}</Breakable>
                            </span>
                        </li>
                    ))}
                </ul>
            </div>
        </ListCard>
    );
}
