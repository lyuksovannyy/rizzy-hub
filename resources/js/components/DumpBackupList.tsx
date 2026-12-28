import type { ReactNode } from 'react';

import { backupColumns, byDay, isRestorable } from '@/components/history/cells';
import OperationLog from '@/components/history/OperationLog';
import Breakable from '@/components/ui/Breakable';
import DataList from '@/components/ui/list/DataList';
import type { RowAction } from '@/components/ui/list/DataList';
import { formatTime } from '@/lib/time';
import { download } from '@/lib/unsavedText';
import type { DumpBackupRow, Paged } from '@/types/history';

const groupings = [byDay<DumpBackupRow>()];
const copies = ({ stored_on, missed }: DumpBackupRow) => ({ held: stored_on, of: stored_on.length + missed.length });

/** The history of backups kept as one file: a managed database's dumps, or the hub's own bundles. */
export default function DumpBackupList({
    id,
    logs,
    backups,
    destinations,
    restore,
    toolbar,
    empty,
}: {
    id: 'database-backups' | 'hub-backups';
    /** Where a backup's log and file are, without its UUID. */
    logs: '/database-backups' | '/hub-backups';
    backups: Paged<DumpBackupRow>;
    /** The names to filter by. */
    destinations: string[];
    restore?: (backup: DumpBackupRow) => RowAction;
    toolbar?: ReactNode;
    empty: ReactNode;
}) {
    return (
        <DataList
            id={id}
            label="Backups"
            noun={['backup', 'backups']}
            rowId={(backup) => backup.uuid}
            columns={backupColumns(destinations, copies)}
            groupings={groupings}
            initial={{ sort: [{ id: 'created', desc: true }] }}
            source={{ kind: 'server', only: ['backups'], ...backups }}
            actions={(backup) =>
                isRestorable(backup.status)
                    ? {
                          primary: restore?.(backup) ?? null,
                          menu: [
                              {
                                  label: 'Download',
                                  icon: 'download',
                                  hint:
                                      id === 'hub-backups' ? 'Opens only with the recovery key' : 'It is not encrypted',
                                  onSelect: () => download(`${logs}/${backup.uuid}/download`),
                              },
                          ],
                      }
                    : {}
            }
            expand={(backup) => (
                <div className="space-y-2 py-1 text-sm">
                    {backup.reason && <p className="wrap-anywhere text-danger">{backup.reason}</p>}
                    {backup.missed.map((why) => (
                        <p key={why} className="wrap-anywhere text-warning">
                            {why}
                        </p>
                    ))}
                    <p className="font-mono text-xs text-fg-muted">
                        <Breakable>{backup.key}</Breakable>
                    </p>
                    <OperationLog
                        url={`${logs}/${backup.uuid}/log`}
                        label={`Backup, ${formatTime(backup.created_at)}`}
                        status={backup.status}
                    />
                </div>
            )}
            toolbar={toolbar}
            empty={empty}
        />
    );
}
