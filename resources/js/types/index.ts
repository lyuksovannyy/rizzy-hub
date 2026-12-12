export interface AuthUser {
    id: number;
    name: string;
    email: string;
}

export interface SharedProps {
    name: string;
    auth: AuthUser | null;
    unlockedUntil: number | null;
    status: string | null;
    [key: string]: unknown;
}

export interface Container {
    id: string;
    name: string;
    image: string;
    state: string;
    status: string;
    labels: Record<string, string>;
    ports: string[];
}

export interface Service {
    name: string;
    url: string;
    group: string;
    icon: string | null;
    running: boolean;
}

export type CheckStatus = 'ok' | 'warn' | 'fail';

export interface Check {
    key: string;
    status: CheckStatus;
    detail: string;
    hint: string | null;
}

export interface Preflight {
    hostname: string | null;
    user: string | null;
    uid: number | null;
    os_id: string | null;
    checks: Check[];
}

export interface Server {
    id: number;
    name: string;
    host: string;
    port: number;
    username: string;
    public_key: string;
    status: string;
    checked_at: string | null;
    wg_address: string | null;
    wg_public_key: string | null;
    wg_gateway: boolean;
    wg_endpoint: string | null;
}

export interface Project {
    id: number;
    name: string;
    created_at: string;
    services?: ProjectService[];
}

export interface ProjectService {
    id: number;
    project_id: number;
    server_id: number | null;
    name: string;
    app_name: string;
    compose: string;
    status: string;
    created_at: string;
    updated_at: string;
    server?: Server | null;
}

export interface Deployment {
    id: number;
    service_id: number;
    action: 'deploy' | 'stop' | 'remove';
    status: 'queued' | 'running' | 'succeeded' | 'failed';
    log: string | null;
    created_at: string;
    finished_at: string | null;
}

export type VolumeKind = 'named' | 'external' | 'bind';

export interface Volume {
    service: string;
    kind: VolumeKind;
    source: string;
    target: string;
}
