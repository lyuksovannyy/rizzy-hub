import type { BackupSettings } from '@/types/backups';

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
