import type { AppHost, Machine } from '@/types/apps';

/** An outpost of Authentik on one server, as `/sso` lists it. */
export interface OutpostRow {
    uuid: string;
    /** `new` when it was never deployed, `failed` when its first deploy did, `stopped` when somebody stopped it. */
    status:
        | 'new'
        | 'installing'
        | 'failed'
        | 'updating'
        | 'deploying'
        | 'running'
        | 'stopped'
        | 'unreachable'
        | 'removing';
    /** Why it isn't running, or why its last operation failed. */
    reason: string | null;
    service: string;
    name: string;
    server: Machine;
    /** Hostnames whose visitors it asks to sign in. */
    guards: string[];
    /** Hostnames it is about to take over; until then Authentik itself asks. */
    expects: string[];
    answered_at: string | null;
    created_at: string;
}

export interface OutpostHost extends AppHost {
    /** What an outpost there wouldn't do yet. */
    note: string | null;
}

export interface OutpostOverview {
    /** The Authentik they belong to. */
    core: string;
    core_name: string;
    /** Why none can be added. */
    blocked: string | null;
    hosts: OutpostHost[];
    rows: OutpostRow[];
}
