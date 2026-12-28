import type { ServerPage } from '@/lib/list';
import type { Look } from '@/types/look';

/** One page of a server list, as `support::lists` answers it. */
export type Paged<T> = ServerPage<T>;

type JobStatus = 'queued' | 'running' | 'succeeded' | 'failed';

interface Operation {
    uuid: string;
    /** Why it failed, in one line. */
    reason: string | null;
    created_at: string;
    finished_at: string | null;
    /** The day it started on where the hub is, for grouping. */
    day: string;
}

export type DeploymentAction = 'deploy' | 'stop' | 'remove' | 'restore';

export interface DeploymentRow extends Operation {
    action: DeploymentAction;
    status: JobStatus | 'waiting' | 'cancelled';
    /** Null on deployments from before the hub kept it. */
    trigger: 'manual' | 'push' | 'hub' | 'rollback' | 'update' | 'restore' | null;
    commit: string | null;
    /** The images its Compose file named, without their registry; only where there is no commit. */
    images: string[];
    /** Asked to stop, which it does before its next step. */
    cancelling: boolean;
    /** Its new containers are in service, so it can only be finished. */
    past_cancelling: boolean;
    /** The service runs what this one deployed. */
    current: boolean;
    /** The deployment this one returned to. */
    restores: { uuid: string; created_at: string } | null;
    /** Whether the service can return to it, and if not why; null where that makes no sense. */
    rollback: { reason: string | null } | null;
    has_snapshot: boolean;
    service: { uuid: string; name: string } & Look;
    project: { uuid: string; name: string } & Look;
}

/** What keeps a deploy from ending. */
export interface WaitsFor {
    /** The machine, for the middle of a sentence. */
    machine: string;
    /** What its engine said, as a sentence. Null when the machine doesn't answer. */
    refusal: string | null;
}

/** A project the deployments can be filtered by. Names repeat. */
export interface ProjectChoice {
    uuid: string;
    name: string;
}

/** What `GET /deployments/{uuid}/rollback` answers. */
export interface RollbackPreview {
    reason: string | null;
    server: string;
    images: { service: string; image: string | null; id: string; same: boolean }[];
    compose_differs: boolean;
    variables: string[];
    commit: string | null;
    current_commit: string | null;
    branch: string | null;
    undeployed: boolean;
}

/** What `GET /deployments/{uuid}/snapshot` answers. */
export interface DeployedVersion {
    compose: string | null;
    commit: string | null;
    images: Record<string, string> | null;
    variables: string[];
}

/** The newest deployment, for the service's overview. */
export type LatestDeployment = Pick<
    DeploymentRow,
    | 'uuid'
    | 'action'
    | 'status'
    | 'trigger'
    | 'reason'
    | 'commit'
    | 'images'
    | 'cancelling'
    | 'created_at'
    | 'finished_at'
>;

interface BackupBase extends Operation {
    trigger: 'schedule' | 'manual' | 'upload';
    /** `partial` is a good backup that left something out; `missing` one whose copies are all gone. */
    status: JobStatus | 'partial' | 'missing';
    size_bytes: number;
}

export interface BackupRow extends BackupBase {
    volumes: string[];
    dumps: string[];
    /** What it left out besides copies, such as a container that did not start again. */
    left: string[];
    /** Of an uploaded one: the service its data is of, and since when. */
    from: { service: string; created_at: string } | null;
    /** What it is tied to; null on one from before the hub kept that. */
    belongs: {
        service: string;
        project: string;
        repository: { url: string; branch: string; path: string; commit: string | null } | null;
        /** The start of the Compose file's hash; null where only its volumes are known. */
        compose: string | null;
        /** Whether that file is still the saved one. */
        is_saved_file: boolean;
    } | null;
    /** An uploaded one no storage took, whose file the hub still has. */
    can_store_again: boolean;
    copies: { destination: string; status: JobStatus; detail: string | null }[];
}

/** A backup kept as one file: a database dump, or the hub itself. */
export interface DumpBackupRow extends BackupBase {
    key: string;
    /** The destinations holding it. */
    stored_on: string[];
    /** Why each of the others doesn't. */
    missed: string[];
}
