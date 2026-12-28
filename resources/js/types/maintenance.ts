import type { Machine } from '@/types/inventories';
import type { Look } from '@/types/look';

/** How the image of a container that asks for newer ones stands against its registry. */
export interface ImageStanding {
    state: 'available' | 'current' | 'unknown';
    image: string | null;
    /** A newer version, when its tag changes too. */
    version: string | null;
    /** Why nobody can tell, or why the hub doesn't install it by itself. */
    detail: string | null;
    /** It did not work or was rolled back, so the hub waits for another. */
    held_back: boolean;
    /** Why not from here either is in `detail`. */
    blocked: boolean;
    /** The places whose data an update deletes, because their volumes have no name. */
    loses: string | null;
    /** Null until it was asked about since the last deploy. */
    checked_at: string | null;
}

/** By Compose service, those that ask for newer images. */
export type ImageStandings = Partial<Record<string, ImageStanding>>;

/** A container on the Maintenance page. */
export interface UpdatedContainer extends ImageStanding {
    name: string;
    title: string;
    icon: string | null;
    /** Null when the hub didn't start it. */
    service: ({ uuid: string; name: string } & Look) | null;
    server: Machine;
    busy: boolean;
}

export interface CleanedMachine {
    name: string;
    images: number;
    freed: number;
    volumes: number;
    containers: number;
    /** What was left alone, and why. */
    notes: string[];
}

export interface MaintenanceSettings {
    cleanup_enabled: boolean;
    cleanup_hour: number;
    kept_versions: number;
    cleanup_leftovers: boolean;
    cleanup_untagged: boolean;
    cleanup_untagged_days: number;
    cleaned_at: string | null;
    cleanup_report: { machines: CleanedMachine[]; folders: number } | null;
    updates_hour: number;
    updates_checked_at: string | null;
}
