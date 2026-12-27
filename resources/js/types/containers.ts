import type { Display, Look } from '@/types/look';

/** A machine the hub reads containers from; the hub's own is `local`. */
export interface Machine extends Look {
    id: string;
    name: string;
    runtime: 'Podman' | 'Docker';
}

/** What a machine answered, sent as the deferred prop `on_{id}`. */
export interface Answer<T> {
    rows: T[];
    error: string | null;
}

/** What a container, image or volume is part of; null for something started by hand. */
export interface Owner extends Look {
    /** `removed`: the hub started it for something that is gone since. */
    kind: 'service' | 'database' | 'removed' | 'compose' | 'hub';
    key: string;
    name: string;
    href: string | null;
}

export interface Container {
    id: string;
    name: string;
    display: Display;
    image: string;
    image_id: string;
    /** For `ui/Status`. */
    status: string;
    status_detail: string | null;
    exit_code: number;
    error: string;
    health: string | null;
    health_output: string | null;
    created: string | null;
    started: string | null;
    finished: string | null;
    restarts: number;
    restart_policy: string;
    command: string[];
    /** Names only; the values never leave the machine. */
    env: string[];
    mounts: { kind: string; source: string; target: string; read_only: boolean }[];
    networks: { name: string; address: string | null }[];
    ports: string[];
    owner: Owner | null;
    /** What the hub is doing with it. No action on it is taken meanwhile. */
    busy: string | null;
    /** Why it can't be stopped or removed: it is the hub's own. */
    kept: string | null;
    /** Why it can't be restarted from here. */
    no_restart: string | null;
}

export interface Image {
    id: string;
    tags: string[];
    repositories: string[];
    size: number;
    created: string | null;
    used_by: { container: string; display: Display; owner: Owner | null }[];
    /** Why it can't be deleted. */
    kept: string | null;
    /** Untagged, unused and not from today: ticked in the cleanup to begin with. */
    leftover: boolean;
}

export interface Volume {
    name: string;
    driver: string;
    created: string | null;
    anonymous: boolean;
    size: number | null;
    used_by: { container: string; display: Display }[];
    owner: Owner | null;
    kept: string | null;
}
