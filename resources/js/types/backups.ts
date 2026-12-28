import type { Machine } from '@/types/inventories';
import type { Look } from '@/types/look';

/** When backups are made and how many good ones stay. */
export interface BackupSettings {
    schedule: 'daily' | 'weekly';
    /** The hour, in the hub's time zone, from which they start. */
    hour: number;
    keep: number;
}

/** How well something is backed up; each is a word of `ui/Status`. */
export type Standing =
    | 'off'
    | 'idle'
    | 'nothing'
    | 'nowhere'
    | 'unreadable'
    | 'scheduled'
    | 'stale'
    | 'failed'
    | 'missed'
    | 'partial'
    | 'protected';

/** The hub's verdict on the backups of one service or database, or of the hub itself. */
export interface BackupReport {
    standing: Standing;
    /** How much of it: "2 of 3 copies". */
    detail: string | null;
    reason: string | null;
    /** The newest good one that a destination still has. */
    last_good_at: string | null;
    last_attempt_at: string | null;
    /** When the next one may start; null when none is coming. */
    next_at: string | null;
    notes: string[];
}

/** A service with a volume of its own, or a database the hub runs, as `/backups` lists it. */
export interface BackupServiceRow extends Look {
    kind: 'service' | 'database';
    /** What a database runs on: "MariaDB". */
    engine: string | null;
    uuid: string;
    name: string;
    project: ({ uuid: string; name: string } & Look) | null;
    server: Machine;
    schedule: 'daily' | 'weekly' | 'off';
    hour: number;
    needs_attention: boolean;
    report: BackupReport;
    /** Good backups that a destination still has. */
    good: number;
    /** The hub is doing something to it, a backup or anything else. */
    busy: boolean;
    backing_up: boolean;
}

/** What counts for a service, with what it would take from its project. */
export interface BackupPlan extends BackupSettings {
    enabled: boolean;
    inherits: boolean;
    project: BackupSettings;
    /** Its own, kept on record while it follows the project. */
    own: BackupSettings;
    /** Why a backup would find nothing to copy, going by what runs and not by an edit nobody deployed. */
    nothing: string | null;
    /** The newest one that can be restored, uploaded ones aside. */
    latest: { uuid: string; created_at: string } | null;
    /** Its good backups that can be restored, uploaded ones aside: what the number to keep counts. */
    kept: number;
    report: BackupReport;
    /** All its backups that a destination has, uploaded ones too, and the names of those destinations. */
    stored: { count: number; on: string[] };
}

/** A project's own settings, as its row has them. */
export interface ProjectBackups {
    backup_enabled: boolean;
    backup_schedule: BackupSettings['schedule'];
    backup_hour: number;
    backup_keep: number;
}

export type DifferenceLevel = 'none' | 'slight' | 'major';

/** How a backup differs from the service as it is saved now, the worst first. */
export interface Comparison {
    level: DifferenceLevel;
    differences: { level: DifferenceLevel; text: string }[];
}
