import type { Display, Look } from '@/types/look';

export interface AuthUser {
    id: number;
    name: string;
    email: string;
}

export interface SharedAppearance {
    panelName: string | null;
    theme: 'dark' | 'light' | 'system';
    /** A preset name or #rrggbb. */
    accent: string;
    radius: 'none' | 'small' | 'medium' | 'large';
    /** A preset key or an installed font's name. */
    font: string;
    iconStyle: 'normal' | 'duotone' | 'fill' | 'pixelated';
    background: { url: string; kind: 'image' | 'video'; dim: number } | null;
    favicon: string | null;
    style: string;
}

export interface SharedProps {
    /** What this installation is called when the owner chose no panel name. */
    appName: string;
    appearance: SharedAppearance;
    auth: AuthUser | null;
    unlockedUntil: number | null;
    /** The server's clock when the page was sent, in Unix seconds. */
    now: number;
    /** The time zone the hub keeps its days and schedules in, such as `Europe/Berlin`; null when it has no name. */
    hubTimezone: string | null;
    /** What the unlock dialog offers; sent only while locked. */
    unlockMethods: { passkeys: boolean; totp: boolean } | null;
    /** Why the unlock dialog opened by itself, after a form was sent while locked. */
    unlockPrompt: string | null;
    status: string | null;
    /** Catalog apps, each with its own tab. */
    apps: { key: string; name: string }[];
    [key: string]: unknown;
}

/** A container of a service, as the service's page shows it. */
export interface ServiceContainer {
    name: string;
    /** The Compose service it runs. */
    service: string | null;
    display: Display;
    image: string;
    /** For `ui/Status`. */
    status: string;
    status_detail: string | null;
    /** What its health check said last, or why it could not start. */
    reason: string | null;
    has_check: boolean;
    started: string | null;
    ports: string[];
    volumes: { name: string; target: string; unnamed: boolean }[];
}

export interface Service {
    name: string;
    url: string;
    group: string;
    icon: string | null;
    /** As in `Display`. */
    logo?: Display['logo'];
    /** For `ui/Status`. */
    status: string;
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

export interface Server extends Look {
    uuid: string;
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
    local: boolean;
    runtime: 'podman' | 'docker';
}

export interface Project extends Look {
    uuid: string;
    name: string;
    summary: string | null;
    tags: string[];
    created_at: string;
    services?: ProjectService[];
}

export interface ProjectService extends Look {
    uuid: string;
    project_id: number;
    server_id: number | null;
    name: string;
    app_name: string;
    summary: string | null;
    compose: string;
    status: string;
    git_provider_id: number | null;
    repository: string | null;
    branch: string | null;
    compose_path: string | null;
    commit: string | null;
    internal_host: string | null;
    created_at: string;
    updated_at: string;
    server?: Server | null;
}

export interface BackupCopy {
    destination: string;
    status: 'queued' | 'running' | 'succeeded' | 'failed';
    detail: string | null;
}

export interface Backup {
    uuid: string;
    trigger: 'schedule' | 'manual';
    status: 'queued' | 'running' | 'succeeded' | 'failed';
    size: string;
    volumes: string[];
    dumps: string[];
    log: string | null;
    created_at: string;
    copies: BackupCopy[];
}

export interface Database {
    uuid: string;
    project_id: number;
    server_id: number | null;
    service_id: number | null;
    name: string;
    /** A key of the prop `engines`. */
    engine: string;
    version: string | null;
    container: string;
    port: number;
    database_name: string | null;
    username: string | null;
    status: string;
    log: string | null;
    backup_schedule: 'daily' | 'weekly' | 'off';
    backup_keep: number;
    backup_hour: number;
    created_at: string;
    updated_at: string;
    server?: Server | null;
}

/** A dump of a managed database, or a sealed copy of the hub itself. */
export interface DumpBackup {
    /** Set on database dumps, which can be restored from their own URL. */
    uuid?: string;
    trigger: 'schedule' | 'manual';
    status: 'queued' | 'running' | 'succeeded' | 'failed';
    key: string;
    size_bytes: number;
    stored_on: string | null;
    log: string | null;
    created_at: string;
}

export interface Deployment {
    id: number;
    service_id: number;
    action: 'deploy' | 'stop' | 'remove' | 'restore';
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

export interface S3Destination {
    uuid: string;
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
    uuid: string;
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

export interface GitProvider {
    uuid: string;
    name: string;
    kind: 'github' | 'forgejo';
    base_url: string;
    account: string;
}

export interface GitRepository {
    full_name: string;
    default_branch: string;
    private: boolean;
}

/** Where a service's Compose file comes from, when it comes from a repository. */
export interface GitSource {
    provider: Pick<GitProvider, 'uuid' | 'name' | 'kind' | 'base_url'> | null;
    /** `owner/name` at an account, or the address of a public repository in `url`. */
    repository: string | null;
    url: string | null;
    branch: string;
    compose_path: string;
    commit: string | null;
    /** The Compose file in force builds images out of the repository. */
    builds: boolean;
    /** Files the service has of its own. `changed`: the repository's is another since; `gone`: it has none any more. */
    overrides: { path: string; changed: boolean; gone: boolean }[];
    webhook_url: string;
    webhook_secret: string | null;
}
