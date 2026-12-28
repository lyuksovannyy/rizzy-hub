/** The Single sign-on page, as `src/http/handlers/sso.rs` and `src/support/sso_wiring.rs` send it. */

import type { Machine as AppMachine } from '@/types/apps';
import type { Machine } from '@/types/inventories';
import type { Look } from '@/types/look';

export interface AuthentikSetup {
    state: 'installing' | 'creating_admin' | 'verifying' | 'ready' | 'incomplete' | 'suspended';
    admin_username: string | null;
    failure: string | null;
}

/** An Authentik install, and how far its setup got. */
export interface Provider extends Look {
    uuid: string;
    name: string;
    status: string;
    project: string;
    server: Machine;
    url: string | null;
    setup: AuthentikSetup;
    /** Apps and domains that sign in through it. */
    dependents: string[];
}

/** What an incomplete setup allows; asked of Authentik itself, so it arrives after the page. */
export type NextStep =
    | { step: 'finish' }
    | { step: 'done' }
    | { step: 'start_over' }
    | { step: 'unknown'; reason: string };

export type WiringState = 'wired' | 'queued' | 'wiring' | 'failed' | 'not_wired' | 'waiting_for_authentik';

/** Something that signs in through Authentik, or could: the hub, an app or a guarded domain. */
export interface Connection extends Look {
    /** `panel`, `app:<service>` or `guard:<domain>`. */
    target: string;
    kind: 'panel' | 'app' | 'guard';
    name: string;
    /** The catalog app it is, or the one behind the domain. */
    app: string | null;
    service: string | null;
    state: WiringState;
    /** Connected right now, whatever the last attempt came to. */
    connected: boolean;
    /** Something of a sign-in is set up and can be taken away. */
    attached: boolean;
    /** Someone disconnected it, so only asking for it connects it again. */
    off: boolean;
    /** The Authentik it goes through, or would. */
    authentik: string | null;
    group: string | null;
    group_url: string | null;
    wired_at: string | null;
    /** Why it failed, or what is left to do. */
    problem: string | null;
    /** Why it can't be connected now. */
    blocked: string | null;
    wiring: string | null;
}

export interface SetupHost extends AppMachine {
    /** Why Authentik can't go here, in the same words for every machine with that problem. */
    problem: string | null;
    /** What to know before it goes here. */
    note: string | null;
}

export interface ProxyOption {
    uuid: string;
    server: string;
}

export interface AdminDefaults {
    name: string;
    username: string;
    email: string;
}
