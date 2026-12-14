import StatusDot, { statusLabel } from '@/components/StatusDot';
import type { DumpBackup } from '@/types';
import Time from '@/components/ui/Time';
import Pagination, { usePagination } from '@/components/ui/Pagination';

export function humanSize(bytes: number): string {
    const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
    let value = bytes;
    let unit = 0;
    while (value >= 1024 && unit < units.length - 1) {
        value /= 1024;
        unit += 1;
    }
    return unit === 0 ? `${bytes} B` : `${value.toFixed(1)} ${units[unit]}`;
}

/** The last non-empty log line, which is where a failed job says why. */
export function lastLine(log: string | null): string | null {
    return (
        log
            ?.split('\n')
            .map((line) => line.trim())
            .filter(Boolean)
            .at(-1) ?? null
    );
}

export default function DumpBackupList({
    backups,
    action,
}: {
    backups: DumpBackup[];
    action?: (backup: DumpBackup) => React.ReactNode;
}) {
    const page = usePagination(backups, 'database-backups');
    if (backups.length === 0) return <p className="text-sm text-fg-subtle">No backups yet.</p>;

    return (
        <>
            {page.items.map((backup) => (
                <details key={backup.key} className="border-t border-line pt-2 text-sm">
                    <summary className="flex cursor-pointer flex-wrap items-center gap-3">
                        <StatusDot status={backup.status === 'running' ? 'deploying' : backup.status} />
                        <Time value={backup.created_at} className="text-fg" />
                        <span className="text-fg-subtle">{backup.trigger}</span>
                        {backup.status !== 'succeeded' && (
                            <span className={backup.status === 'failed' ? 'text-danger' : 'text-fg-muted'}>
                                {statusLabel(backup.status)}
                            </span>
                        )}
                        {backup.size_bytes > 0 && (
                            <span className="text-fg-subtle">{humanSize(backup.size_bytes)}</span>
                        )}
                        <span className="ml-auto text-xs text-fg-muted">
                            {backup.stored_on?.split('\n').join(', ')}
                        </span>
                    </summary>
                    {backup.status === 'failed' && lastLine(backup.log) && (
                        <p className="mt-1 text-xs break-all text-danger">{lastLine(backup.log)}</p>
                    )}
                    <div className="mt-2 space-y-2">
                        <p className="font-mono text-xs break-all text-fg-subtle">{backup.key}</p>
                        {action && backup.status === 'succeeded' && action(backup)}
                        {backup.log && (
                            <pre className="max-h-64 overflow-auto rounded-lg border border-line bg-code p-3 font-mono text-xs whitespace-pre-wrap text-fg">
                                {backup.log}
                            </pre>
                        )}
                    </div>
                </details>
            ))}
            <Pagination state={page} label="Backups" />
        </>
    );
}
