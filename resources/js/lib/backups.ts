import type { BackupSettings } from '@/types/backups';

export const clock = (hour: number) => `${String(hour).padStart(2, '0')}:00`;

/** "daily at 03:00, keep 3" */
export const inShort = ({ schedule, hour, keep }: BackupSettings) => `${schedule} at ${clock(hour)}, keep ${keep}`;

/**
 * How many backups the next good one pushes out once only `keep` stay, given how many each service
 * has. Zero unless the number goes down, because replacing one a night is not news.
 */
export function pushedOut(stored: number[], keep: number, before: number): number {
    if (!Number.isInteger(keep) || keep < 1 || keep >= before) return 0;

    return stored.reduce((sum, count) => sum + Math.max(0, count + 1 - keep), 0);
}
