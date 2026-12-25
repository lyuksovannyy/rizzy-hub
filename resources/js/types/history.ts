import type { ServerPage } from '@/lib/list';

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
    status: JobStatus | 'waiting';
    /** Null on deployments from before the hub kept it. */
    trigger: 'manual' | 'push' | 'hub' | null;
    service: { uuid: string; name: string };
    project: { uuid: string; name: string };
}

/** A project the deployments can be filtered by. Names repeat. */
export interface ProjectChoice {
    uuid: string;
    name: string;
}

/** The newest deployment with the last lines of its log, for the service's overview. */
export interface LatestDeployment extends Pick<
    DeploymentRow,
    'uuid' | 'action' | 'status' | 'trigger' | 'created_at' | 'finished_at'
> {
    log: string;
}

interface BackupBase extends Operation {
    trigger: 'schedule' | 'manual';
    /** `partial` is a good backup that didn't reach every destination. */
    status: JobStatus | 'partial';
    size_bytes: number;
}

export interface BackupRow extends BackupBase {
    volumes: string[];
    dumps: string[];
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
