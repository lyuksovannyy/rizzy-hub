import { statusLabel } from '@/components/ui/Status';
import type { BackupReport, BackupServiceRow, BackupSettings, Standing } from '@/types/backups';

export const clock = (hour: number) => `${String(hour).padStart(2, '0')}:00`;

/** "daily at 03:00, keep 3" */
export const inShort = ({ schedule, hour, keep }: BackupSettings) => `${schedule} at ${clock(hour)}, keep ${keep}`;

/**
 * How many backups the next good ones delete beyond the usual one for one, once only `keep` stay, given
 * how many each service has. Also for a number that is saved already: nothing goes before that backup.
 */
export function pushedOut(stored: number[], keep: number): number {
    if (!Number.isInteger(keep) || keep < 1) return 0;

    return stored.map((count) => count + 1 - keep).reduce((sum, gone) => (gone > 1 ? sum + gone : sum), 0);
}

/** Every verdict, the ones that need somebody first and the worst of them on top. */
export const standings: Standing[] = [
    'nowhere',
    'unreadable',
    'stale',
    'failed',
    'missed',
    'partial',
    'scheduled',
    'protected',
    'idle',
    'nothing',
    'off',
];

/** Whether somebody has to do something about it: `Standing::needs_attention` of the hub. */
export const needsAttention = (standing: Standing) => standings.indexOf(standing) < standings.indexOf('scheduled');

export const standingOptions = standings.map((value) => ({ value, label: statusLabel(value) }));

export const scheduleLabels: Record<BackupServiceRow['schedule'], string> = {
    daily: 'Daily',
    weekly: 'Weekly',
    off: 'Off',
};

export const scheduleOptions = Object.entries(scheduleLabels).map(([value, label]) => ({ value, label }));

/** What a verdict means where it doesn't give a reason itself. */
export function meaning({ standing, reason, last_good_at }: BackupReport): string | null {
    if (reason) return reason;
    switch (standing) {
        case 'off':
            return last_good_at
                ? 'No new backups are made by themselves. Those there are stay.'
                : 'No backups are made by themselves.';
        case 'idle':
            return 'It is not running, so nothing is due. Backups go on after its next deploy.';
        default:
            return null;
    }
}
