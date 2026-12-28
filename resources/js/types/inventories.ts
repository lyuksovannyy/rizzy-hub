import type { BackupReport, ProjectBackups } from '@/types/backups';
import type { Database } from '@/types';
import type { Figures, Seen } from '@/types/health';
import type { Look } from '@/types/look';

/** The server something runs on; `null` is the hub's own machine. */
export type Machine = ({ uuid: string; name: string } & Look) | null;

/** The hub's own machine once it was added as a server: the prop `this_machine`. */
export type ThisMachine = ({ name: string } & Look) | null;

/** A tag some project carries, and how many do. */
export interface KnownTag {
    tag: string;
    count: number;
}

export interface ProjectRow extends Look, ProjectBackups {
    uuid: string;
    name: string;
    tags: string[];
    summary: string | null;
    /** A service's icon is its app's logo where nobody chose one. */
    services: ({
        uuid: string;
        name: string;
        status: string;
        /** An operation runs on it or waits, which the status may not say yet. */
        busy: boolean;
        server: Machine;
    } & Look)[];
    /** Databases the hub runs on their own, not those inside a Compose file. */
    databases: number;
    /** How many good backups each service has that follows the project's backup settings. */
    backup_followers: number[];
    created_at: string;
    updated_at: string;
}

/** `icon` is what to draw: its app's logo where nobody chose one. */
export interface ServiceRow extends Look {
    uuid: string;
    name: string;
    /** What somebody chose, which the form edits. */
    own_icon: string | null;
    app_icon: `brand:${string}` | null;
    /** It has no Compose file yet. */
    blank: boolean;
    app_name: string;
    summary: string | null;
    status: string;
    /** The look at its containers that confirms or corrects the status. */
    seen?: Seen | null;
    server: Machine;
    repository: string | null;
    branch: string | null;
    commit: string | null;
    internal_host: string | null;
    /** `off` unless the service opted in; else how often, by its own settings or its project's. */
    backup_schedule: 'daily' | 'weekly' | 'off';
    /** How well it is backed up; null while it is off. */
    backup: BackupReport | null;
    /** The hostnames somebody attached, without the service's own .internal name; the widest reach first. */
    domains: string[];
    /** The one of them to open in a browser. */
    address: string | null;
    engines: Database['engine'][];
    last_deploy: { status: string; at: string } | null;
    created_at: string;
    updated_at: string;
}

export interface DatabaseRow {
    uuid: string;
    name: string;
    engine: Database['engine'];
    version: string | null;
    status: string;
    server: Machine;
    container: string;
    backup_schedule: 'daily' | 'weekly' | 'off';
    /** How well it is backed up. */
    backup: BackupReport;
    seen?: Seen | null;
    created_at: string;
}

export interface ServerRow extends Figures, Look {
    uuid: string;
    name: string;
    host: string;
    port: number;
    username: string;
    runtime: 'podman' | 'docker';
    status: string;
    /** Why the last check could not reach it. */
    status_detail: string | null;
    checked_at: string | null;
    wg_address: string | null;
    wg_gateway: boolean;
    wg_endpoint: string | null;
    /** The hub's own machine. */
    local: boolean;
    /** How many services and separate databases run on it. */
    hosted: number;
    proxy: boolean;
    /** Why it can't be removed yet. */
    kept: string | null;
    created_at: string;
}

/** A service or a separate database on a server. The icon of a database is its engine's logo. */
export interface HostedRow extends Look {
    kind: 'service' | 'database';
    uuid: string;
    name: string;
    status: string;
    seen?: Seen | null;
    project: ({ uuid: string; name: string } & Look) | null;
}

export interface DestinationRow {
    uuid: string;
    /** A Garage on one of the hub's servers, looked after on its app page as well. */
    garage: boolean;
    name: string;
    endpoint: string;
    region: string;
    bucket: string;
    access_key: string;
    path_style: boolean;
    status: string;
    status_detail: string | null;
    checked_at: string | null;
    created_at: string;
    /** The managed server it runs on; `null` for anything else, this machine included. */
    server: Machine;
    /** Good backups that no other destination has. */
    only_copies: number;
    /** Set when a copy kept here is lost together with the machine it came from. */
    warning: string | null;
}

export interface Gateway {
    uuid: string;
    name: string;
    /** Where the other servers dial it. */
    endpoint: string;
}

export interface GitAccountRow {
    uuid: string;
    name: string;
    kind: 'github' | 'forgejo';
    base_url: string;
    account: string;
    /** How many services deploy from it. */
    services: number;
    created_at: string;
}
