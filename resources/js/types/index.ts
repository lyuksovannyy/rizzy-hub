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

export interface S3Destination {
    id: number;
    name: string;
    endpoint: string;
    region: string;
    bucket: string;
    access_key: string;
    path_style: boolean;
    priority: number;
    server_id: number | null;
    status: string;
    status_detail: string | null;
    checked_at: string | null;
}

export interface DnsProvider {
    id: number;
    name: string;
    kind: string;
}

export interface DnsZone {
    id: string;
    name: string;
    status: string;
}

export interface DnsRecord {
    id: string;
    name: string;
    type: string;
    content: string;
    ttl: number;
    proxied: boolean;
    proxiable: boolean;
    priority: number | null;
    data: { priority?: number; weight?: number; port?: number; target?: string } | null;
    comment: string | null;
}

export interface ManagedDnsRecord {
    id: number;
    record_id: string;
    owner: string;
}
