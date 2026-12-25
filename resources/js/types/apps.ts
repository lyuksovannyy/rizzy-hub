/** One of the hub's machines, as far as installing an app on it goes. */
export interface Machine {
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
}

export type Topology = 'single' | 'per_server' | 'core_with_outposts';
export type SignOn = 'provider' | 'oidc' | 'guard';
export type AppCategory = 'development' | 'operations';

export type SignInState =
    | { state: 'own' }
    | { state: 'connected'; through: string }
    | { state: 'guarded'; through: string | null }
    | { state: 'stranded' }
    | { state: 'setup'; setup: string };

/** A service that runs a catalog app. */
export interface AppInstall {
    uuid: string;
    name: string;
    status: string;
    failure: string | null;
    role: 'core' | 'instance' | 'outpost';
    /** The hub installed it; otherwise it only recognised the image. */
    managed: boolean;
    /** Whether it is the T3 Code people open; null for apps without a main copy. */
    main: boolean | null;
    project: string;
    host: Machine;
    url: string | null;
    sign_in: SignInState;
    created_at: string;
}

export interface CatalogApp {
    key: string;
    name: string;
    summary: string;
    first_login: string;
    category: AppCategory;
    topology: Topology;
    sign_on: SignOn;
    /** The page that manages it, for an app with one of its own. */
    page: string | null;
    installs: AppInstall[];
    /** Why no machine can take another copy. */
    blocked: string | null;
    hosts: AppHost[];
}

export interface ProxyOption {
    uuid: string;
    server: string;
}
