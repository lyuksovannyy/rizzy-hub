import { statusLabel } from '@/components/ui/Status';

/** Every state of a service or a database, in the order they need a look. */
export const workloadStatuses = [
    'failed',
    'down',
    'missing',
    'partial',
    'unhealthy',
    'deploying',
    'restoring',
    'removing',
    'stopped',
    'new',
    'running',
];
/** Nothing of it runs. A failed deploy or stop is not that: the containers from before it may be up. */
export const isOff = (status: string) => ['new', 'stopped'].includes(status);
export const workloadStatusOptions = workloadStatuses.map((value) => ({ value, label: statusLabel(value) }));
export const byUrgency = ({ status }: { status: string }) => workloadStatuses.indexOf(status);
