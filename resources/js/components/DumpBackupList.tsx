import StatusDot from '@/components/StatusDot';
import type { DumpBackup } from '@/types';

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

export default function DumpBackupList({
    backups,
    action,
}: {
    backups: DumpBackup[];
    action?: (backup: DumpBackup) => React.ReactNode;
}) {
    if (backups.length === 0) return <p className="text-sm text-zinc-500">No backups yet.</p>;

    return (
        <>
            {backups.map((backup) => (
                <details key={backup.key} className="border-t border-zinc-800 pt-2 text-sm">
                    <summary className="flex cursor-pointer flex-wrap items-center gap-3">
                        <StatusDot status={backup.status === 'running' ? 'deploying' : backup.status} />
                        <span className="text-zinc-300">{backup.created_at}</span>
                        <span className="text-zinc-500">{backup.trigger}</span>
                        {backup.size_bytes > 0 && <span className="text-zinc-500">{humanSize(backup.size_bytes)}</span>}
                        <span className="ml-auto text-xs text-zinc-400">
                            {backup.stored_on?.split('\n').join(', ')}
                        </span>
                    </summary>
                    <div className="mt-2 space-y-2">
                        <p className="font-mono text-xs break-all text-zinc-500">{backup.key}</p>
                        {action && backup.status === 'succeeded' && action(backup)}
                        {backup.log && (
                            <pre className="max-h-64 overflow-auto rounded-lg bg-black p-3 font-mono text-xs whitespace-pre-wrap text-zinc-300">
                                {backup.log}
                            </pre>
                        )}
                    </div>
                </details>
            ))}
        </>
    );
}
