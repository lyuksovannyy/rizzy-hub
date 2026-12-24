import { statusLabel } from '@/components/ui/Status';

/** Every state of a service or a database, in the order they need a look. */
export const workloadStatuses = ['failed', 'deploying', 'restoring', 'removing', 'stopped', 'new', 'running'];
export const workloadStatusOptions = workloadStatuses.map((value) => ({ value, label: statusLabel(value) }));
export const byUrgency = ({ status }: { status: string }) => workloadStatuses.indexOf(status);
