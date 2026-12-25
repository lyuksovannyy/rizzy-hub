/** The health watch's last look at a service's containers. The service's `status` already says what it found. */
export interface Seen {
    at: string;
    /** Too long ago to pass for now, so say when it was. */
    stale: boolean;
    /** What is wrong, by the names in the Compose file. */
    detail: string | null;
}

/** A server's latest figures from the health watch, which looks every five minutes. */
export interface Figures {
    /** When it last tried. */
    sampled_at: string | null;
    /** Why it could not get in; the figures are then from the last time it could. */
    sample_error: string | null;
    cpu_percent: number | null;
    memory_used_bytes: number | null;
    memory_total_bytes: number | null;
    disk_used_bytes: number | null;
    disk_total_bytes: number | null;
}

/** One look at a server. Figures are percentages, and all null when it could not be reached. */
export interface Look {
    at: string;
    cpu: number | null;
    memory: number | null;
    disk: number | null;
}
