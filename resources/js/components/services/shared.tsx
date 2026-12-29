import type { Volume } from '@/types';
import type { Display } from '@/types/look';
import type { PortFinding } from '@/types/ports';

/** Asked wherever a service can be stopped. */
export const stopQuestion = (name: string) =>
    `Stop ${name}? Its containers are kept, and it answers nobody until you deploy it again.`;

/** Why a service without a Compose file isn't deployed: `deploys::BLANK` on the hub. */
export const BLANK = 'Add a Compose file or a repository first.';

export interface StackInfo {
    volumes: Volume[];
    warnings: string[];
    /** What is against the ports of the saved file. */
    ports: PortFinding[];
    error: string | null;
    /** Compose services that aren't databases: where a connection URL can go. */
    apps: string[];
    /** How each Compose service is shown. */
    displays: Record<string, Display>;
}
