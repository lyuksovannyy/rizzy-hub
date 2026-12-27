/** When backups are made and how many good ones stay. */
export interface BackupSettings {
    schedule: 'daily' | 'weekly';
    /** The hour, in the hub's time zone, from which they start. */
    hour: number;
    keep: number;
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
    /** Its good backups that can be restored, uploaded ones aside: what the number to keep counts. */
    kept: number;
}

/** A project's own settings, as its row has them. */
export interface ProjectBackups {
    backup_enabled: boolean;
    backup_schedule: BackupSettings['schedule'];
    backup_hour: number;
    backup_keep: number;
}
