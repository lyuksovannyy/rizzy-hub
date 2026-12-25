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
/** Deployed and not stopped, whatever its containers do since. */
export const isUp = (status: string) => ['running', 'down', 'missing', 'partial', 'unhealthy'].includes(status);
export const workloadStatusOptions = workloadStatuses.map((value) => ({ value, label: statusLabel(value) }));
export const byUrgency = ({ status }: { status: string }) => workloadStatuses.indexOf(status);
