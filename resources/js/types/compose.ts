import type { Display } from '@/types/look';
import type { PortFinding } from '@/types/ports';

/** One Compose service of a file, from the hub's parser: `hub_ops::compose_edit::ComposeBlock`. */
export interface ComposeBlock {
    service: string;
    image: string | null;
    /** The tag of `image`. */
    version: string | null;
    built: boolean;
    /** Ready to draw. */
    display: Display;
    /** The label as it is written, for editing. */
    icon: string | null;
    /** The key of the database engine it runs. */
    engine: string | null;
    update: ComposeUpdate;
    /** As pairs, `8080:80`. A port alone is one the machine picks. */
    ports: string[];
    volumes: ComposeBlockVolume[];
    /** What the file says about a health check. */
    check: BlockCheck;
    /** A check to start from, indented for `text`. Only where one can be added. */
    check_example: string | null;
    /** Its piece of the file, from its name on. Empty when `reason` is set. */
    text: string;
    /** Why its version can't be changed. */
    version_reason: string | null;
    /** Why the hub can't update it by itself. */
    update_reason: string | null;
    /** Why it can only be edited in the full text. */
    reason: string | null;
}

/** `no_test` has a `healthcheck` that names no test, `not_needed` is a job, which only has to end. */
export type BlockCheck = 'in_file' | 'off' | 'no_test' | 'missing' | 'not_needed';

export type ComposeUpdate = 'off' | 'same_tag' | 'patch';

export interface ComposeBlockVolume {
    kind: 'named' | 'external' | 'bind';
    /** What the file calls it, which is what `attach_volume` takes, or the path on the machine. */
    name: string;
    /** What the engine calls a volume from outside the file. */
    external: string | null;
    target: string;
    read_only: boolean;
    /** Why `detach_volume` would refuse it. */
    reason: string | null;
}

/** What `POST /services/{service}/compose-edits` changes. Texts left out are the saved ones. */
export type ComposeChange = { compose?: string; env?: string } & (
    | { change: 'none' }
    | {
          change: 'details';
          service: string;
          /** What is left out stays, and what is empty goes. */
          display_name?: string;
          icon?: string;
          version?: string;
          update?: ComposeUpdate;
      }
    | { change: 'block'; service: string; block: string }
    | { change: 'attach_volume'; service: string; volume: string; target: string; read_only: boolean }
    | { change: 'detach_volume'; service: string; target: string }
    | {
          change: 'database';
          engine: string;
          /** Empty means the newest. */
          version?: string;
          /** The Compose service that gets its address. */
          app?: string;
          update?: ComposeUpdate;
      }
);

export interface ComposeAnswer {
    compose: string;
    /** Only a `database` changes it. The hub trims what it is sent, so don't take it otherwise. */
    env: string;
    blocks: ComposeBlock[];
    warnings: string[];
    /** What is against its ports. Empty when the text can't be read. */
    ports: PortFinding[];
    /** Why nothing was changed, or why the text can't be deployed. */
    error: string | null;
    note: string | null;
}
