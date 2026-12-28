import type { BackupPlan } from '@/types/backups';
import type { Look } from '@/types/look';

/** One of the hub's machines, as far as installing an app on it goes. */
export interface Machine extends Look {
    /** `local` for the hub's own, else the server's UUID. */
    key: string;
    /** Its server page; the hub's own machine has none until it is added. */
    server: string | null;
    name: string;
    local: boolean;
    status: string | null;
}

export interface AppHost extends Machine {
    /** Why the app can't go here. */
    reason: string | null;
    /** What to know before it goes here. */
    note: string | null;
}

export type Topology = 'single' | 'per_server' | 'core_with_outposts';
export type SignOn = 'provider' | 'oidc' | 'guard' | 'none';

/** How people get in to a copy, as far as the hub's Authentik goes. */
export interface SignInState {
    /** `WiringState` of `types/sso`, `not_supported`, or for an Authentik how far its setup got. */
    state: string;
    /** The Authentik it goes through. */
    through: string | null;
    /** Why it isn't connected, or what to look at although it is. */
    problem: string | null;
}

export interface OpenRegistration {
    /** Its Compose file says so; otherwise the file leaves it to the app's own settings. */
    certain: boolean;
    /** The setting that closes it, and where it goes. */
    setting: string;
    place: 'environment' | 'compose';
}

/**
 * A service that runs a catalog app, or a Garage, which the hub knows as an S3 destination. `icon` is what to
 * draw: the app's logo where nobody chose one.
 */
export interface AppInstall extends Look {
    uuid: string;
    /** Where it is looked after: its service, or S3 storage. */
    page: string;
    name: string;
    status: string;
    failure: string | null;
    role: 'core' | 'instance' | 'outpost';
    /** The hub installed it; otherwise it only recognised the image. */
    managed: boolean;
    /** Whether it is the T3 Code people open; null for apps without a main copy. */
    main: boolean | null;
    /** What the last linking run said about a T3 Code. */
    link: string | null;
    project: string | null;
    host: Machine;
    url: string | null;
    /** Null while there is nothing to connect: a T3 Code without a public domain, or storage. */
    sign_in: SignInState | null;
    /** Set while strangers can make themselves an account in it. */
    open_registration: OpenRegistration | null;
    /** A T3 Code's backups, which its removal leaves in the storages unless told otherwise. */
    stored: BackupPlan['stored'] | null;
    /** Good backups that are on this Garage and nowhere else. */
    only_copies: number | null;
    created_at: string;
}

export interface CatalogApp {
    key: string;
    name: string;
    summary: string;
    /** How to sign in to the copy there is, or the first time to a new one. */
    first_login: string;
    topology: Topology;
    sign_on: SignOn;
    /** The page that manages it, for an app with one of its own. */
    page: string | null;
    installs: AppInstall[];
    /** Why no machine can take another copy. */
    blocked: string | null;
    hosts: AppHost[];
}

/** A coding agent T3 Code can carry. */
export interface HarnessChoice {
    key: string;
    name: string;
    chosen: boolean;
}

export interface ProxyOption {
    uuid: string;
    server: string;
}
